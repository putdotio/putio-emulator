mod common;

use std::io::{Read, Write};
use std::thread;

use common::{Putemu, VIDEO, status};
use serde_json::{Value, json};

fn reset(world: &Putemu) {
    assert_eq!(world.control("POST", "reset", &Value::Null).0, 200);
}

fn position(world: &Putemu) -> Value {
    let path = format!("/v2/files/1001/start-from?oauth_token={}", world.token);
    world.get(&path).1["start_from"].clone()
}

fn set_position(world: &Putemu) -> (u16, Value) {
    let token = &world.token;
    let path = format!("/v2/files/1001/start-from/set?oauth_token={token}");
    world.send("POST", &path, &[], r#"{"time":30}"#)
}

#[test]
fn a_reset_in_the_middle_of_a_video_gives_a_new_world() {
    let putemu = Putemu::start(&[]);
    let used = putemu.world(&json!({}));
    let effect = json!({ "bytes_per_second": 50_000 });
    used.fault(&json!({ "operation": "media.content", "effect": effect }));
    used.fault(&json!({ "operation": "files.next", "effect": { "status": 503 } }));
    let now = json!({ "now": "2030-02-03T04:05:06Z" });
    assert_eq!(used.control("POST", "clock", &now).0, 200);
    let config = format!("/v2/config/theme?oauth_token={}", used.token);
    used.send("PUT", &config, &[], r#"{"value":"dark"}"#);
    set_position(&used);
    let (_, code) = used.get("/v2/oauth2/oob/code?app_id=1");

    let mut video = used.open_video();
    let mut bytes = vec![0; 1000];
    video.read_exact(&mut bytes).unwrap();
    assert!(used.view().contains("2030-02-03T04:05:06"));
    reset(&used);
    let _ = video.read_to_end(&mut bytes);
    assert!(bytes.len() < VIDEO.len() / 2, "{}", bytes.len());

    let fresh = putemu.world(&json!({}));
    assert_eq!(used.view(), fresh.view());
    let video = used.video.strip_prefix(&used.url).unwrap();
    assert_eq!(used.get(video).0, 200);
    assert!(!used.view().contains("2030-02-03"));
    let code = code["code"].as_str().unwrap();
    assert_eq!(used.get(&format!("/v2/oauth2/oob/code/{code}")).0, 404);
}

#[test]
fn a_stalled_reply_ends() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "stall_after": 1000 });
    putemu.fault(&json!({ "operation": "media.content", "effect": effect }));
    let mut video = putemu.open_video();
    video.read_exact(&mut [0; 1000]).unwrap();
    reset(&putemu);
    let mut rest = Vec::new();
    if let Err(error) = video.read_to_end(&mut rest) {
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
    }
    assert!(rest.is_empty());
}

#[test]
fn waiting_requests_get_an_error_and_change_nothing() {
    let putemu = Putemu::start(&[]);
    for effect in [json!("hold"), json!({ "delay_ms": 60_000 })] {
        putemu
            .fault(&json!({ "operation": "files.start-from.set", "effect": &effect, "times": 1 }));
        thread::scope(|scope| {
            let waiting = scope.spawn(|| set_position(&putemu));
            putemu.wait_for_fault("times", 0);
            let held = u64::from(effect == "hold");
            putemu.wait_for_fault("waiting", held);
            reset(&putemu);
            let (status, error) = waiting.join().unwrap();
            assert_eq!(
                (status, &error["error_type"]),
                (503, &json!("PUTEMU_RESET"))
            );
        });
        assert_eq!(position(&putemu), 0);
    }
}

#[test]
fn a_write_that_began_before_the_reset_does_not_land() {
    let putemu = Putemu::start(&[]);
    let late = putemu.begin_write(11);
    reset(&putemu);
    assert_eq!(status(late), 503);
    assert_eq!(position(&putemu), 0);
    assert_eq!(putemu.log(&[]).len(), 1);
}

#[test]
fn a_control_that_began_before_the_reset_changes_nothing() {
    let putemu = Putemu::start(&[]);
    let new = putemu.view();
    let fault = json!({ "operation": "files.list", "effect": { "status": 503 } });
    let hold = json!({ "operation": "files.list", "effect": "hold" });
    for (name, body) in [
        ("fault", fault),
        ("clock", json!({ "now": "2030-02-03T04:05:06Z" })),
    ] {
        reset(&putemu);
        let body = body.to_string();
        let mut late = putemu.begin_control(name, body.len());
        reset(&putemu);
        late.write_all(body.as_bytes()).unwrap();
        assert_eq!(status(late), 400, "{name}");
        assert_eq!(putemu.view(), new, "{name}");
    }

    let code = |world: &Putemu| {
        let code = world.get("/v2/oauth2/oob/code?app_id=1").1["code"].clone();
        code.as_str().unwrap().to_owned()
    };
    let known = code(&putemu);
    reset(&putemu);
    let release = json!({ "operation": "files.list" });
    let approve = json!({ "code": known });
    for (name, body) in [
        ("fault/clear", json!({})),
        ("fault/release", release),
        ("approve", approve),
        ("reset", json!({})),
    ] {
        let body = body.to_string();
        let mut late = putemu.begin_control(name, body.len());
        reset(&putemu);
        assert_eq!(code(&putemu), known);
        putemu.fault(&hold);
        let list = format!("/v2/files/list?oauth_token={}", putemu.token);
        thread::scope(|scope| {
            let held = scope.spawn(|| putemu.get(&list).0);
            putemu.wait_for_fault("waiting", 1);
            late.write_all(body.as_bytes()).unwrap();
            assert_eq!(status(late), 400, "{name}");
            putemu.wait_for_fault("waiting", 1);
            let token = putemu.get(&format!("/v2/oauth2/oob/code/{known}")).1;
            assert_eq!(token["oauth_token"], Value::Null, "{name}");
            putemu.control("POST", "fault/clear", &Value::Null);
            assert_eq!(held.join().unwrap(), 200, "{name}");
        });
    }
}
