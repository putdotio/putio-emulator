#![allow(dead_code, reason = "each test file uses only a part")]

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const VIDEO: &[u8] = include_bytes!("../../assets/counter.mp4");
/// Reads a reply to its end and returns its status.
pub fn status(mut stream: TcpStream) -> u16 {
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split(' ').nth(1).unwrap_or_default();
    status.parse().unwrap()
}

/// Reads until `putemu` ends the connection. A silent connection is a failure.
pub fn rest(mut stream: TcpStream) -> Vec<u8> {
    let mut rest = Vec::new();
    if let Err(error) = stream.read_to_end(&mut rest) {
        assert_eq!(error.kind(), ErrorKind::ConnectionReset);
    }
    rest
}

/// Asks again until there is an answer.
pub fn wait_for<T>(mut ask: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(answer) = ask() {
            return answer;
        }
        assert!(start.elapsed() < DEADLINE, "nothing came");
        // Each question can take a port.
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn names(list: &Value) -> Vec<String> {
    let files = list["files"].as_array().unwrap().iter();
    let names = files.map(|file| file["name"].as_str().unwrap().to_owned());
    names.collect()
}

/// Long enough for a slow machine. Only a broken putemu needs all of it.
pub const DEADLINE: Duration = Duration::from_secs(10);
/// A connection for each request, because a fault can end one.
static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| agent(0));
/// Keeps its connection, for a test that asks many times. A system has few ports.
pub static STEADY: LazyLock<ureq::Agent> = LazyLock::new(|| agent(1));

fn agent(idle: usize) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(DEADLINE * 2))
        .max_idle_connections(idle)
        .build()
        .into()
}
pub const CACHE: &str = env!("CARGO_TARGET_TMPDIR");

/// One world. The first one stops its `putemu` when this value goes away.
pub struct Putemu {
    child: Option<Child>,
    pub url: String,
    pub token: String,
    pub video: String,
    secret: String,
}

impl Putemu {
    pub fn start(args: &[&str]) -> Self {
        let mut child = spawn(
            Command::new(env!("CARGO_BIN_EXE_putemu"))
                .args(["--json", "--port", "0", "start"])
                .args(args)
                .env("XDG_CACHE_HOME", CACHE)
                .stdout(Stdio::piped()),
        );
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = lines.next().unwrap().unwrap();
        // putemu ends when nobody reads its output.
        std::thread::spawn(move || lines.for_each(drop));
        Self::new(Some(child), &serde_json::from_str(&line).unwrap())
    }

    /// Nobody reads its output after the first line, and the pipe stays open.
    pub fn start_unread() -> (Self, impl Sized) {
        let mut child = spawn(
            Command::new(env!("CARGO_BIN_EXE_putemu"))
                .args(["--json", "--port", "0", "start"])
                .env("XDG_CACHE_HOME", CACHE)
                .stdout(Stdio::piped()),
        );
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let putemu = Self::new(Some(child), &serde_json::from_str(&line).unwrap());
        (putemu, output)
    }

    fn new(child: Option<Child>, started: &Value) -> Self {
        let text = |name: &str| started[name].as_str().unwrap().to_owned();
        Self {
            child,
            url: text("url"),
            token: text("token"),
            video: started["video"].as_str().unwrap_or_default().to_owned(),
            secret: text("secret"),
        }
    }

    /// Another world in the same `putemu`.
    pub fn world(&self, options: &Value) -> Self {
        let (status, started) = self.control("POST", "world", options);
        assert_eq!(status, 200, "{started}");
        Self::new(None, &started)
    }

    pub fn control(&self, method: &str, name: &str, body: &Value) -> (u16, Value) {
        let headers = [("authorization", &*self.secret())];
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        self.send(method, &format!("/_putemu/{name}"), &headers, &body)
    }

    pub fn fault(&self, fault: &Value) {
        let (status, reply) = self.control("POST", "fault", fault);
        assert_eq!(status, 200, "{reply}");
    }

    /// Returns when the first fault has this value: how many wait, or how often it still acts.
    pub fn wait_for_fault(&self, name: &str, value: u64) {
        wait_for(|| {
            let faults = self.control("GET", "fault", &Value::Null).1;
            (faults["faults"][0][name] == value).then_some(())
        });
    }

    /// Moves the clock to this time of one day.
    pub fn at(&self, time: &str) {
        let now = json!({ "now": format!("2030-01-01T{time}Z") });
        assert_eq!(self.control("POST", "clock", &now).0, 200);
    }

    /// Asks as the account that is signed in from the start.
    pub fn read(&self, path: &str) -> (u16, Value) {
        let sign = if path.contains('?') { '&' } else { '?' };
        self.get(&format!("{path}{sign}oauth_token={}", self.token))
    }

    pub fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let token = format!("Bearer {}", self.token);
        self.send(
            "POST",
            path,
            &[("authorization", &token)],
            &body.to_string(),
        )
    }

    /// The names in a folder.
    pub fn names(&self, folder: u64) -> Vec<String> {
        names(&self.read(&format!("/v2/files/list?parent_id={folder}")).1)
    }

    pub fn download(&self, id: &Value) -> Vec<u8> {
        let token = &self.token;
        let url = format!("{}/v2/files/{id}/download?oauth_token={token}", self.url);
        let mut reply = ureq::get(url).call().unwrap();
        reply.body_mut().read_to_vec().unwrap()
    }

    pub fn download_token(&self) -> String {
        let info = self.read("/v2/account/info?download_token=1").1;
        let token = info["info"]["download_token"].as_str().unwrap();
        assert_ne!(token, self.token);
        token.to_owned()
    }

    pub fn latest_event(&self) -> Value {
        let (status, body) = self.read("/v2/events/list?per_page=1");
        assert_eq!(status, 200);
        body["events"][0].clone()
    }

    /// Opens the event's source like a browser, with only the token in the link.
    #[track_caller]
    pub fn download_torrent(&self, event: &Value) -> Vec<u8> {
        let token = self.download_token();
        let id = &event["id"];
        let url = format!("{}/v2/events/{id}/torrent?oauth_token={token}", self.url);
        let source = event["source"].as_str().unwrap();
        assert_eq!(source, url);
        let mut reply = STEADY.get(source).call().unwrap();
        assert_eq!(reply.status(), 200);
        reply.body_mut().read_to_vec().unwrap()
    }

    /// Sends the first part of a request and leaves the connection open.
    pub fn open(&self, request: &str) -> TcpStream {
        let mut stream = TcpStream::connect(self.url.strip_prefix("http://").unwrap()).unwrap();
        stream.set_read_timeout(Some(DEADLINE)).unwrap();
        stream.set_nodelay(true).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream
    }

    /// Sends a write without its body. Returns when `putemu` waits for the rest.
    pub fn begin_write(&self, length: usize) -> TcpStream {
        self.begin("/v2/files/1001/start-from/set", &self.token, length)
    }

    /// The same for a control.
    pub fn begin_control(&self, name: &str, length: usize) -> TcpStream {
        self.begin(&format!("/_putemu/{name}"), &self.secret, length)
    }

    fn begin(&self, path: &str, token: &str, length: usize) -> TcpStream {
        let mut stream = self.open(&format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: {length}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n",
        ));
        let mut ready = [0; 25];
        stream.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"HTTP/1.1 100 Continue\r\n\r\n");
        stream
    }

    /// Opens the video and reads the head of the reply.
    pub fn open_video(&self) -> TcpStream {
        let path = self.video.strip_prefix(&self.url).unwrap();
        let mut stream = self.open(&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap().to_lowercase();
        let length = format!("content-length: {}\r\n", VIDEO.len());
        assert!(head.contains(&length), "{head}");
        stream
    }

    /// Everything that a client or a test can see, without what differs by design.
    pub fn view(&self) -> String {
        let ask = |path: &str, secret: &str| {
            let headers = [("authorization", &*format!("Bearer {secret}"))];
            self.send_by(&STEADY, "GET", path, &headers, "").1
        };
        let read = |path: &str| ask(path, &self.token);
        let mut parts = vec![
            ask("/_putemu/log", &self.secret),
            ask("/_putemu/fault", &self.secret),
            read("/v2/account/info?download_token=1"),
            read("/v2/config"),
            read("/v2/trash/list"),
        ];
        for folder in [0, 101, 102, 103] {
            parts.push(read(&format!("/v2/files/list?parent_id={folder}")));
        }
        let text = Value::from(parts).to_string();
        let name = self.token.strip_suffix("-token").unwrap();
        text.replace(&self.url, "URL").replace(name, "NAME")
    }

    /// Stops it like a person does, so it can clean up.
    pub fn stop(&mut self) {
        let mut child = self.child.take().unwrap();
        let process = child.id().to_string();
        let mut kill = spawn(Command::new("kill").arg(process));
        assert!(kill.wait().unwrap().success());
        assert!(child.wait().unwrap().success());
    }

    pub fn state_file(&self) -> PathBuf {
        format!("{CACHE}/putemu/{}.json", self.port()).into()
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
        self.send_by(&AGENT, method, path, headers, body)
    }

    pub fn send_by(
        &self,
        agent: &ureq::Agent,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (u16, Value) {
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
        let body = response.body_mut().read_to_vec().unwrap();
        (
            response.status().as_u16(),
            serde_json::from_slice(&body).unwrap_or(Value::Null),
        )
    }

    pub fn secret(&self) -> String {
        format!("Bearer {}", self.secret)
    }
}

impl Drop for Putemu {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn run(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_putemu"));
    command.env("XDG_CACHE_HOME", CACHE).args(args);
    command.stdin(Stdio::null());
    let child = spawn(command.stdout(Stdio::piped()).stderr(Stdio::piped()));
    child.wait_with_output().unwrap()
}

/// On macOS a program that starts while a pipe opens can inherit it and keep it open.
/// So everything that opens a pipe or starts a program takes turns.
pub fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn spawn(command: &mut Command) -> Child {
    let _turn = turn();
    command.spawn().unwrap()
}
