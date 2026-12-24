use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Output, Stdio};

use serde_json::{Value, json};

const CACHE: &str = env!("CARGO_TARGET_TMPDIR");

struct Putemu {
    child: Child,
    url: String,
}

impl Putemu {
    fn start(args: &[&str]) -> Self {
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
        }
    }

    fn port(&self) -> &str {
        self.url.rsplit(':').next().unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        run(&[&["--json", "--port", self.port()], args].concat())
    }

    fn log(&self, args: &[&str]) -> Vec<Value> {
        let output = self.run(&[&["log"], args].concat());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn get(&self, path: &str) -> (u16, Value) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = agent.get(format!("{}{path}", self.url)).call().unwrap();
        let body = response.body_mut().read_to_string().unwrap();
        (
            response.status().as_u16(),
            serde_json::from_str(&body).unwrap_or(Value::Null),
        )
    }
}

impl Drop for Putemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_putemu"))
        .env("XDG_CACHE_HOME", CACHE)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_its_version() {
    let output = run(&["--version"]);
    assert!(output.status.success());
    let version = format!("putemu {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), version);
}

#[test]
fn says_when_nothing_runs_on_the_port() {
    let output = run(&["--port", "1", "approve", "ABCDEF"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("not running on port 1")
    );
}

#[test]
fn a_device_signs_in_after_approval() {
    let putemu = Putemu::start(&[]);
    let (status, code) = putemu.get("/v2/oauth2/oob/code?app_id=1&client_name=TV");
    assert_eq!(status, 200);
    let code = code["code"].as_str().unwrap();
    let check = format!("/v2/oauth2/oob/code/{code}");
    assert_eq!(
        putemu.get(&check),
        (200, json!({ "oauth_token": null, "status": "OK" }))
    );

    assert!(!putemu.run(&["approve", "WRONG"]).status.success());
    assert!(
        putemu
            .run(&["approve", &code.to_lowercase()])
            .status
            .success()
    );

    let (_, checked) = putemu.get(&check);
    let token = checked["oauth_token"].as_str().unwrap();
    let (status, list) = putemu.get(&format!("/v2/files/list?oauth_token={token}"));
    assert_eq!(
        (status, list["files"][0]["name"].as_str()),
        (200, Some("Films"))
    );
}

#[test]
fn can_approve_every_device_by_itself() {
    let putemu = Putemu::start(&["--approve-codes"]);
    let (_, code) = putemu.get("/v2/oauth2/oob/code?app_id=1");
    let (_, checked) = putemu.get(&format!(
        "/v2/oauth2/oob/code/{}",
        code["code"].as_str().unwrap()
    ));
    assert!(checked["oauth_token"].is_string());
}

#[test]
fn reports_what_it_does_not_know() {
    let putemu = Putemu::start(&[]);
    let token = "oauth_token=putemu-token";
    let (status, error) = putemu.get(&format!("/v2/rss/list?{token}"));
    assert_eq!(
        (status, error["error_type"].as_str()),
        (501, Some("PUTEMU_UNKNOWN_REQUEST"))
    );
    assert!(
        error["error_message"]
            .as_str()
            .unwrap()
            .contains("GET /v2/rss/list")
    );
    assert_eq!(putemu.get(&format!("/v2/files/list?{token}")).0, 200);
    assert_eq!(
        putemu.get(&format!("/v2/files/list?{token}&hidden=1")).0,
        200
    );

    let unknown = putemu.log(&["--unknown"]);
    assert_eq!(unknown.len(), 2);
    assert_eq!(unknown[0]["path"], "/v2/rss/list");
    assert_eq!(unknown[1]["unknown_options"], json!(["hidden"]));
    let log = putemu.log(&[]);
    assert_eq!(log.len(), 3);
    assert!(!json!(log).to_string().contains("putemu-token"));
}

#[test]
fn controls_need_the_secret_and_refuse_web_pages() {
    let putemu = Putemu::start(&[]);
    assert_eq!(putemu.get("/_putemu/log").0, 403);

    let state = std::fs::read(format!("{CACHE}/putemu/{}.json", putemu.port())).unwrap();
    let state: Value = serde_json::from_slice(&state).unwrap();
    let secret = format!("Bearer {}", state["secret"].as_str().unwrap());
    let status = |origin: Option<&str>| {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut request = agent
            .get(format!("{}/_putemu/log", putemu.url))
            .header("authorization", &secret);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        request.call().unwrap().status().as_u16()
    };
    assert_eq!(status(None), 200);
    assert_eq!(status(Some("https://example.com")), 403);
}
