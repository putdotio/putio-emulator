use std::error::Error;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::area::operations;
use crate::fault::Fault;
use crate::server::{App, json_reply, lock};

pub const PREFIX: &str = "/_putemu/";

/// Controls need the secret and never answer a web page.
pub fn handle(app: &App, path: &str, parts: &Parts, body: &Bytes) -> Response {
    let expected = format!("Bearer {}", app.secret);
    let allowed = parts
        .headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| value.as_bytes() == expected.as_bytes());
    if !allowed || parts.headers.contains_key(header::ORIGIN) {
        return json_reply(StatusCode::FORBIDDEN, &json!({ "error": "not allowed" }));
    }
    match (parts.method.as_str(), path) {
        ("POST", "approve") => {
            let code = serde_json::from_slice::<Value>(body)
                .ok()
                .and_then(|body| Some(body["code"].as_str()?.trim().to_uppercase()));
            if code.is_some_and(|code| lock(&app.world).auth.approve(&code)) {
                json_reply(StatusCode::OK, &json!({ "approved": true }))
            } else {
                let error = "putemu did not give out this code";
                json_reply(StatusCode::NOT_FOUND, &json!({ "error": error }))
            }
        }
        ("POST", "fault") => match serde_json::from_slice::<Fault>(body) {
            Ok(fault)
                if (400..600).contains(&fault.status)
                    && operations().any(|known| known.name == fault.operation) =>
            {
                let mut faults = lock(&app.faults);
                faults.retain(|known| known.operation != fault.operation);
                faults.push(fault);
                json_reply(StatusCode::OK, &json!({ "added": true }))
            }
            _ => {
                let error = "a fault needs a known operation and a status from 400 to 599";
                json_reply(StatusCode::BAD_REQUEST, &json!({ "error": error }))
            }
        },
        ("GET", "log") => {
            let log = lock(&app.log);
            let requests: Vec<_> = log.entries().collect();
            let body = json!({ "dropped": log.dropped(), "requests": requests });
            json_reply(StatusCode::OK, &body)
        }
        _ => json_reply(
            StatusCode::NOT_FOUND,
            &json!({ "error": "unknown control" }),
        ),
    }
}

/// How the other commands find a running `putemu`.
#[derive(Debug, Deserialize, Serialize)]
pub struct Running {
    pub address: SocketAddr,
    pub secret: String,
}

impl Running {
    pub fn save(&self) -> Result<PathBuf, Box<dyn Error>> {
        let file = state_file(self.address.port())?;
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        if file.exists() {
            fs::remove_file(&file)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&file)?.write_all(&serde_json::to_vec(self)?)?;
        Ok(file)
    }

    pub fn find(port: u16) -> Result<Self, Box<dyn Error>> {
        let text = fs::read(state_file(port)?).map_err(|_| not_running(port))?;
        Ok(serde_json::from_slice(&text)?)
    }

    pub fn call(&self, method: &str, path: &str, body: &str) -> Result<Value, Box<dyn Error>> {
        let timeout = Duration::from_secs(5);
        let mut stream = TcpStream::connect_timeout(&self.address, timeout)
            .map_err(|_| not_running(self.address.port()))?;
        stream.set_read_timeout(Some(timeout))?;
        write!(
            stream,
            "{method} {PREFIX}{path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.address,
            self.secret,
            body.len()
        )?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        let (_, body) = reply
            .split_once("\r\n\r\n")
            .ok_or("putemu sent an empty reply")?;
        let body: Value = serde_json::from_str(body)?;
        match body["error"].as_str() {
            Some(error) => Err(error.into()),
            None => Ok(body),
        }
    }
}

fn not_running(port: u16) -> String {
    format!("putemu is not running on port {port}. Start it with `putemu start --port {port}`.")
}

fn state_file(port: u16) -> Result<PathBuf, Box<dyn Error>> {
    let folder = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join(".cache"))
        });
    let folder = folder.ok_or("there is no home folder to keep the running address in")?;
    Ok(folder.join("putemu").join(format!("{port}.json")))
}
