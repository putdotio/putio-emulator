mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;

use common::{Putemu, rest, status};
use serde_json::{Value, json};

#[test]
fn a_world_has_its_own_address_token_and_data() {
    let putemu = Putemu::start(&[]);
    let one = putemu.world(&json!({}));
    let two = putemu.world(&json!({ "approve_codes": true }));
    let tokens = [&putemu.token, &one.token, &two.token];
    assert_eq!(BTreeSet::from(tokens).len(), 3);
    for world in [&putemu, &one, &two] {
        for token in tokens {
            let expected = if *token == world.token { 200 } else { 401 };
            let list = format!("/v2/files/list?oauth_token={token}");
            assert_eq!(world.get(&list).0, expected, "{token}");
        }
        assert_eq!(ureq::get(&world.video).call().unwrap().status(), 200);
    }

    let theme = |world: &Putemu| {
        let path = format!("/v2/config?oauth_token={}", world.token);
        world.get(&path).1["config"]["theme"].clone()
    };
    let set = format!("/v2/config/theme?oauth_token={}", one.token);
    one.send("PUT", &set, &[], r#"{"value":"dark"}"#);
    assert_eq!(theme(&one), json!("dark"));
    assert_eq!(theme(&two), Value::Null);
    assert_eq!(theme(&putemu), Value::Null);
}

#[test]
fn a_code_works_only_in_its_own_world() {
    let putemu = Putemu::start(&[]);
    let one = putemu.world(&json!({}));
    let auto = putemu.world(&json!({ "approve_codes": true }));
    let sign_in = |world: &Putemu| {
        let code = world.get("/v2/oauth2/oob/code?app_id=1").1["code"].clone();
        code.as_str().unwrap().to_owned()
    };
    let token = |world: &Putemu, code: &str| {
        world.get(&format!("/v2/oauth2/oob/code/{code}")).1["oauth_token"].clone()
    };
    let code = sign_in(&one);
    assert_ne!(sign_in(&putemu), code);
    assert!(!putemu.run(&["approve", &code]).status.success());
    assert_eq!(token(&one, &code), Value::Null);
    assert!(one.run(&["approve", &code]).status.success());
    assert!(token(&one, &code).is_string());
    assert!(token(&auto, &sign_in(&auto)).is_string());
}

#[test]
fn a_fault_and_the_log_stay_in_their_world() {
    let putemu = Putemu::start(&[]);
    let (one, two) = (putemu.world(&json!({})), putemu.world(&json!({})));
    let fault = json!({ "operation": "files.list", "effect": { "status": 503 } });
    assert_eq!(one.control("POST", "fault", &fault).0, 200);
    let list = |world: &Putemu| {
        let path = format!("/v2/files/list?oauth_token={}", world.token);
        world.get(&path).0
    };
    assert_eq!((list(&one), list(&two), list(&two)), (503, 200, 200));
    assert_eq!((one.log(&[]).len(), two.log(&[]).len()), (1, 2));
    assert_eq!(putemu.log(&[]).len(), 0);
}

#[test]
fn the_command_makes_a_world() {
    let putemu = Putemu::start(&[]);
    let output = putemu.run(&["world"]);
    assert!(output.status.success(), "{output:?}");
    let started: Value = serde_json::from_slice(&output.stdout).unwrap();
    let field = |name: &str| started[name].as_str().unwrap();
    let list = format!(
        "{}/v2/files/list?oauth_token={}",
        field("url"),
        field("token")
    );
    assert_eq!(ureq::get(&list).call().unwrap().status(), 200);
    assert_ne!(field("url"), putemu.url);

    let (status, error) = putemu.control("POST", "world", &json!({ "files": 1 }));
    assert_eq!(status, 400);
    assert!(error["error"].as_str().unwrap().contains("files"));
}

#[test]
fn a_closed_world_leaves_nothing_behind() {
    let putemu = Putemu::start(&[]);
    let stay = putemu.world(&json!({}));
    for by_command in [false, true] {
        let world = putemu.world(&json!({}));
        world.fault(&json!({ "operation": "media.content", "effect": { "stall_after": 1000 } }));
        world.fault(&json!({ "operation": "files.list", "effect": "hold" }));
        let mut video = world.open_video();
        video.read_exact(&mut [0; 1000]).unwrap();
        let begun = world.begin_write(11);
        let idle = world.open("");
        let list = format!("/v2/files/list?oauth_token={}", world.token);
        let held = world.open(&format!(
            "GET {list} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        ));
        while world.control("GET", "fault", &Value::Null).1["faults"][1]["waiting"] != 1 {}

        if by_command {
            assert!(world.run(&["close"]).status.success());
        } else {
            assert_eq!(world.control("POST", "close", &Value::Null).0, 200);
        }
        assert!(!world.state_file().exists());
        let address = world.url.strip_prefix("http://").unwrap();
        drop(TcpListener::bind(address).unwrap());
        assert_eq!(rest(video), b"");
        assert_eq!((status(begun), status(held)), (503, 503));
        assert_eq!(rest(idle), b"");
        assert!(!world.run(&["reset"]).status.success());
    }

    for world in [&putemu, &stay] {
        assert!(world.state_file().exists());
        assert_eq!(ureq::get(&world.video).call().unwrap().status(), 200);
    }
    let (status, error) = putemu.control("POST", "close", &Value::Null);
    assert_eq!(status, 400, "{error}");
    assert!(!putemu.run(&["close"]).status.success());
    assert_eq!(ureq::get(&putemu.video).call().unwrap().status(), 200);
}

#[test]
fn a_close_that_began_before_a_reset_closes_nothing() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({}));
    let mut late = world.begin_control("close", 2);
    world.control("POST", "reset", &Value::Null);
    late.write_all(b"{}").unwrap();
    assert_eq!(status(late), 400);
    assert_eq!(ureq::get(&world.video).call().unwrap().status(), 200);
}

#[test]
fn a_port_is_free_as_soon_as_its_world_closes() {
    let putemu = Putemu::start(&[]);
    for _ in 0..300 {
        let world = putemu.world(&json!({}));
        assert_eq!(world.control("POST", "close", &Value::Null).0, 200);
        TcpListener::bind(world.url.strip_prefix("http://").unwrap()).unwrap();
        assert!(!world.state_file().exists());
    }
}

#[cfg(unix)]
#[test]
fn stopping_ends_every_world_and_leaves_no_file() {
    let mut putemu = Putemu::start(&[]);
    let one = putemu.world(&json!({}));
    let files = [putemu.state_file(), one.state_file()];
    assert!(files.iter().all(|file| file.exists()));
    std::fs::remove_file(&files[0]).unwrap();
    putemu.stop();
    assert!(files.iter().all(|file| !file.exists()));
    assert!(ureq::get(&one.video).call().is_err());
}
