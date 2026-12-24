#![allow(dead_code, reason = "each test file uses only a part")]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Output, Stdio};

use serde_json::Value;

const CACHE: &str = env!("CARGO_TARGET_TMPDIR");

/// A `putemu` that stops when this value goes away.
pub struct Putemu {
    child: Child,
    pub url: String,
    pub video: String,
}

impl Putemu {
    pub fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_putemu"))
            .args(["--json", "--port", "0", "start"])
            .args(args)
            .env("XDG_CACHE_HOME", CACHE)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let started: Value = serde_json::from_str(&line).unwrap();
        Self {
            child,
            url: started["url"].as_str().unwrap().to_owned(),
            video: started["video"].as_str().unwrap().to_owned(),
        }
    }

    fn port(&self) -> &str {
        self.url.rsplit(':').next().unwrap()
    }

    pub fn run(&self, args: &[&str]) -> Output {
        run(&[&["--json", "--port", self.port()], args].concat())
    }

    pub fn log(&self, args: &[&str]) -> Vec<Value> {
        let output = self.run(&[&["log"], args].concat());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub fn get(&self, path: &str) -> (u16, Value) {
        self.send("GET", path, &[], "")
    }

    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, Value) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.url));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut response = if body.is_empty() {
            agent.run(request.body(()).unwrap()).unwrap()
        } else {
            if headers.iter().all(|(name, _)| *name != "content-type") {
                request = request.header("content-type", "application/json");
            }
            agent.run(request.body(body.to_owned()).unwrap()).unwrap()
        };
        let body = response.body_mut().read_to_string().unwrap();
        (
            response.status().as_u16(),
            serde_json::from_str(&body).unwrap_or(Value::Null),
        )
    }

    pub fn secret(&self) -> String {
        let state = std::fs::read(format!("{CACHE}/putemu/{}.json", self.port())).unwrap();
        let state: Value = serde_json::from_slice(&state).unwrap();
        format!("Bearer {}", state["secret"].as_str().unwrap())
    }
}

impl Drop for Putemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_putemu"))
        .env("XDG_CACHE_HOME", CACHE)
        .args(args)
        .output()
        .unwrap()
}
