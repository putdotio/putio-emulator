use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Output, Stdio};

use serde_json::{Value, json};

const CACHE: &str = env!("CARGO_TARGET_TMPDIR");

struct Putemu {
    child: Child,
    url: String,
    video: String,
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
            video: started["video"].as_str().unwrap().to_owned(),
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
        self.send("GET", path, &[], "")
    }

    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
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
            let request = request.header("content-type", "application/json");
            agent.run(request.body(body.to_owned()).unwrap()).unwrap()
        };
        let body = response.body_mut().read_to_string().unwrap();
        (
            response.status().as_u16(),
            serde_json::from_str(&body).unwrap_or(Value::Null),
        )
    }
}

impl Putemu {
    fn secret(&self) -> String {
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
fn starts_with_a_link_to_a_video() {
    let putemu = Putemu::start(&[]);
    let mut response = ureq::get(&putemu.video).call().unwrap();
    assert_eq!(response.headers()["content-type"], "video/mp4");
    let bytes = response.body_mut().read_to_vec().unwrap();
    assert_eq!(bytes, include_bytes!("../assets/counter.mp4"));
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

    let secret = putemu.secret();
    let secret = ("authorization", secret.as_str());
    let origin = ("origin", "https://example.com");
    let status = |headers: &[_]| putemu.send("GET", "/_putemu/log", headers, "").0;
    assert_eq!(status(&[secret]), 200);
    assert_eq!(status(&[secret, origin]), 403);
}

#[test]
fn a_fault_acts_on_its_operation_only() {
    let putemu = Putemu::start(&[]);
    let secret = putemu.secret();
    let add = |fault: Value| {
        let headers = [("authorization", secret.as_str())];
        let fault = fault.to_string();
        putemu.send("POST", "/_putemu/fault", &headers, &fault).0
    };
    let list = "/v2/files/list?oauth_token=putemu-token";
    assert_eq!(
        add(json!({ "operation": "files.nope", "status": 503 })),
        400
    );
    assert_eq!(
        add(json!({ "operation": "files.list", "status": 200 })),
        400
    );
    assert_eq!(putemu.get(list).0, 200);

    assert_eq!(
        add(json!({ "operation": "files.list", "status": 503 })),
        200
    );
    let (status, error) = putemu.get(list);
    assert_eq!(
        (status, error["error_type"].as_str()),
        (503, Some("PUTEMU_FAULT"))
    );
    assert_eq!(
        putemu.get("/v2/account/info?oauth_token=putemu-token").0,
        200
    );
    assert_eq!(putemu.log(&[])[1]["status"], 503);

    add(json!({ "operation": "files.list", "status": 500 }));
    assert_eq!(putemu.get(list).0, 500);
}

#[test]
fn changes_a_config_value_with_put_and_delete() {
    let putemu = Putemu::start(&[]);
    let config = || {
        putemu.get("/v2/config?oauth_token=putemu-token").1["config"]["autoplay_next_video"].clone()
    };
    let path = "/v2/config/autoplay_next_video?oauth_token=putemu-token";
    assert_eq!(config(), json!(true));
    assert_eq!(
        putemu.send("PUT", path, &[], r#"{"value":{"on":false}}"#).0,
        200
    );
    assert_eq!(config(), json!({ "on": false }));
    assert_eq!(putemu.send("DELETE", path, &[], "").0, 200);
    assert_eq!(config(), Value::Null);

    let (status, error) = putemu.send("PATCH", path, &[], "");
    assert_eq!(status, 501);
    assert!(error["error_message"].as_str().unwrap().contains("PATCH"));
    assert_eq!(putemu.log(&["--unknown"]).len(), 1);
}
