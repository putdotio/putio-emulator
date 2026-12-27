use std::error::Error;
use std::fmt::Display;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::area::files::Kind;
use crate::area::playback;
use crate::server::{App, Host, STARTED_AGAIN, json_reply, lock};
use crate::world::{Life, Options};

pub const PREFIX: &str = "/_putemu/";

/// Controls need the secret and never answer a web page.
pub async fn handle(
    host: &Host,
    life: &Life,
    path: &str,
    parts: &Parts,
    body: &Bytes,
) -> Response<Bytes> {
    let expected = format!("Bearer {}", host.app.secret);
    let allowed = parts
        .headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| value.as_bytes() == expected.as_bytes());
    if !allowed || parts.headers.contains_key(header::ORIGIN) {
        return refuse(StatusCode::FORBIDDEN, "not allowed");
    }
    match control(host, life, parts.method.as_str(), path, body).await {
        Ok(body) => json_reply(StatusCode::OK, &body),
        Err(error) => refuse(StatusCode::BAD_REQUEST, error),
    }
}

/// The world that a control works on is the one of its port. A control from before a reset
/// changes nothing.
async fn control(
    host: &Host,
    life: &Life,
    method: &str,
    name: &str,
    body: &[u8],
) -> Result<Value, Box<dyn Error>> {
    let enter = || host.enter(life).ok_or(STARTED_AGAIN);
    match (method, name) {
        ("POST", "world") => {
            let options = serde_json::from_slice(body)?;
            let _world = enter()?;
            let (_, started) = open(&host.app, 0, options)?;
            return Ok(started);
        }
        ("GET", "log") => {
            let log = &enter()?.log;
            let requests: Vec<_> = log.entries().collect();
            return Ok(json!({ "dropped": log.dropped(), "requests": requests }));
        }
        ("GET", "records") => {
            let world = enter()?;
            let records = world
                .records
                .as_ref()
                .ok_or("this world does not record. Make one with `putemu world --record`")?;
            return Ok(json!({ "dropped": records.dropped(), "requests": records.entries() }));
        }
        ("GET", "fault") => return Ok(json!({ "faults": enter()?.faults.list() })),
        ("POST", "close") => host.close(life).await?,
        ("POST", "reset") => enter()?.reset(),
        ("POST", "fault") => {
            let fault = serde_json::from_slice(body)?;
            enter()?.faults.add(fault)?;
        }
        ("POST", "approve") => {
            let code = text(body, "code")?.trim().to_uppercase();
            if !enter()?.approve(&code) {
                return Err(
                    "no device waits with this code. It can be wrong, used or older than an hour"
                        .into(),
                );
            }
        }
        ("POST", "links/expire") => enter()?.expire_links(),
        ("POST", "fault/clear") => enter()?.faults.clear(),
        ("POST", "fault/release") => {
            let operation = text(body, "operation")?;
            let released = enter()?.faults.release(&operation);
            return Ok(json!({ "released": released }));
        }
        ("POST", "clock") => {
            let now = text(body, "now")?.parse()?;
            enter()?.clock = Some(now);
        }
        _ => return Err(format!("putemu has no control {method} {name}").into()),
    }
    Ok(json!({ "done": true }))
}

fn text(body: &[u8], name: &str) -> Result<String, Box<dyn Error>> {
    let body: Value = serde_json::from_slice(body)?;
    let text = body[name]
        .as_str()
        .ok_or_else(|| format!("{name} is missing"))?;
    Ok(text.to_owned())
}

fn refuse(status: StatusCode, error: impl Display) -> Response<Bytes> {
    json_reply(status, &json!({ "error": error.to_string() }))
}

/// Starts a world and says how to use it.
pub fn open(app: &Arc<App>, port: u16, options: Options) -> Result<(u16, Value), String> {
    let host = app
        .open(port, options)
        .map_err(|error| format!("cannot start on port {port}: {error}"))?;
    let world = lock(&host.world);
    let setup = &world.setup;
    let url = setup.url();
    let mut files = world.state.files.all();
    let video = files.find(|file| matches!(file.kind, Kind::Video { .. }));
    let video = video.map(|file| playback::content_url(&url, setup, file.id));
    let started = json!({ "url": url, "token": setup.token, "secret": app.secret, "video": video });
    Ok((setup.address.port(), started))
}

/// How the other commands find a running `putemu`.
#[derive(Debug, Deserialize, Serialize)]
pub struct Running {
    pub address: SocketAddr,
    pub secret: String,
}

impl Running {
    pub fn save(&self) -> io::Result<PathBuf> {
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

fn state_file(port: u16) -> io::Result<PathBuf> {
    let folder = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join(".cache"))
        });
    let folder = folder.ok_or_else(|| {
        io::Error::other("there is no home folder to keep the running address in")
    })?;
    Ok(folder.join("putemu").join(format!("{port}.json")))
}
