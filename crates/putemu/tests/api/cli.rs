use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};

use crate::common::{CACHE, Putemu, STEADY, run, spawn, turn, wait_for};
use serde_json::{Value, json};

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
    assert_eq!(bytes, include_bytes!("../../assets/counter.mp4"));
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

    assert_device_can_browse(&putemu, &check);
}

fn assert_device_can_browse(putemu: &Putemu, check: &str) {
    let (status, checked) = putemu.get(check);
    assert_eq!(status, 200);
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
    let code = code["code"].as_str().unwrap();
    assert_device_can_browse(&putemu, &format!("/v2/oauth2/oob/code/{code}"));
}

#[test]
fn reports_what_it_does_not_know() {
    let putemu = Putemu::start(&[]);
    let token = "oauth_token=putemu-token";
    let (status, error) = putemu.get(&format!("/v2/zips/list?{token}"));
    assert_eq!(
        (status, error["error_type"].as_str()),
        (501, Some("PUTEMU_UNKNOWN_REQUEST"))
    );
    assert!(
        error["error_message"]
            .as_str()
            .unwrap()
            .contains("GET /v2/zips/list")
    );
    assert_eq!(putemu.get(&format!("/v2/files/list?{token}")).0, 200);
    assert_eq!(
        putemu.get(&format!("/v2/files/list?{token}&invisible=1")).0,
        200
    );

    let unknown = putemu.log(&["--unknown"]);
    assert_eq!(unknown.len(), 2);
    assert_eq!(unknown[0]["path"], "/v2/zips/list");
    assert_eq!(unknown[1]["unknown_options"], json!(["invisible"]));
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

#[test]
fn lists_the_options_of_the_address_and_the_form() {
    let output = run(&["--json", "operations"]);
    let text = String::from_utf8(output.stdout).unwrap();
    let operation = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|operation| operation["name"] == "files.list.continue")
        .unwrap();
    assert_eq!(operation["query"], json!({ "per_page": "number" }));
    assert_eq!(
        operation["form"],
        json!({ "cursor": "text", "per_page": "number" })
    );
}

#[test]
fn reports_a_body_that_it_does_not_read() {
    let putemu = Putemu::start(&[]);
    let path = "/v2/config/theme?oauth_token=putemu-token";
    let send = |kind: &str, body: &str| putemu.send("PUT", path, &[("content-type", kind)], body);
    let (status, error) = send("text/plain", "dark");
    assert_eq!(
        (status, error["error_type"].as_str()),
        (501, Some("PUTEMU_UNKNOWN_REQUEST"))
    );
    assert_eq!(send("application/json", "[]").0, 400);
    let large = " ".repeat(1024 * 1024 + 1);
    assert_eq!(send("application/json", &large).0, 413);
    let hidden = format!("{path}&hidden=1");
    assert_eq!(putemu.send("PUT", &hidden, &[], &large).0, 413);

    let log = putemu.log(&[]);
    let seen: Vec<_> = log
        .iter()
        .map(|entry| (&entry["operation"], &entry["status"], &entry["unknown"]))
        .collect();
    let name = json!("config.set");
    assert_eq!(
        seen,
        [
            (&name, &json!(501), &json!(true)),
            (&name, &json!(400), &json!(false)),
            (&name, &json!(413), &json!(false)),
            (&name, &json!(413), &json!(true)),
        ]
    );
    assert_eq!(log[3]["unknown_options"], json!(["hidden"]));
    assert_eq!(putemu.log(&["--unknown"]), [log[0].clone(), log[3].clone()]);
}

fn port_of(putemu: &Putemu) -> &str {
    putemu.url.rsplit(':').next().unwrap()
}

fn run_unread(cache: &str, args: &[&str]) {
    let (reader, writer) = {
        let _turn = turn();
        std::io::pipe().unwrap()
    };
    drop(reader);
    let mut command = Command::new(env!("CARGO_BIN_EXE_putemu"));
    command.args(args).env("XDG_CACHE_HOME", cache);
    command.stdin(Stdio::null()).stdout(writer);
    let output = spawn(command.stderr(Stdio::piped()));
    let output = output.wait_with_output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!((output.status.code(), &*errors), (Some(0), ""), "{args:?}");
}

#[test]
fn a_start_that_nobody_reads_leaves_nothing_behind() {
    let cache = format!("{CACHE}/unread");
    let _ = std::fs::remove_dir_all(&cache);
    run_unread(&cache, &["--port", "0", "start"]);
    let left = std::fs::read_dir(format!("{cache}/putemu")).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn every_command_ends_quietly_when_nobody_reads_its_output() {
    let putemu = Putemu::start(&[]);
    putemu.read("/v2/files/list");
    let (_, code) = putemu.get("/v2/oauth2/oob/code?app_id=1");
    let code = code["code"].as_str().unwrap();
    let port = port_of(&putemu);
    let commands: [(&str, &[&str]); 10] = [
        ("0", &["start"]),
        (port, &["--help"]),
        (port, &["operations"]),
        (port, &["log"]),
        (port, &["world"]),
        (port, &["approve", code]),
        (port, &["fault", "files.list", "status=503"]),
        (port, &["expire-links"]),
        (port, &["reset"]),
        (port, &["close"]),
    ];
    for (port, command) in commands {
        for json in [&[][..], &["--json"]] {
            let other = putemu.world(&json!({}));
            let port = if command == ["close"] {
                port_of(&other)
            } else {
                port
            };
            run_unread(CACHE, &[&["--port", port], json, command].concat());
        }
    }
}

#[test]
fn start_answers_and_ends_when_its_reader_leaves() {
    let mut child = spawn(
        Command::new(env!("CARGO_BIN_EXE_putemu"))
            .args(["--json", "--port", "0", "start"])
            .env("XDG_CACHE_HOME", CACHE)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let started: Value = serde_json::from_str(&line).unwrap();
    let url = started["url"].as_str().unwrap();
    let list = format!("{url}/v2/files/list?oauth_token=putemu-token");
    assert_eq!(ureq::get(&list).call().unwrap().status(), 200);
    let status = wait_for(|| {
        // A program that another test starts at this moment can keep the pipe open for a while.
        let _ = ureq::get(&list).call();
        child.try_wait().unwrap()
    });
    let mut errors = String::new();
    child.stderr.unwrap().read_to_string(&mut errors).unwrap();
    assert_eq!((status.code(), &*errors), (Some(0), ""));
}

#[test]
fn answers_when_nobody_reads_its_output() {
    let (mut putemu, output) = Putemu::start_unread();
    for _ in 0..1500 {
        assert_eq!(putemu.send_by(&STEADY, "GET", "/v2/config", &[], "").0, 401);
    }
    putemu.stop();
    drop(output);
}
