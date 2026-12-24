mod common;

use std::io::{Read, Write};
use std::thread;

use common::{Putemu, VIDEO};
use serde_json::{Value, json};

fn reset(world: &Putemu) {
    assert_eq!(world.control("POST", "reset", &Value::Null).0, 200);
}

/// Everything that a client or a test can see, without what differs by design.
fn view(world: &Putemu) -> String {
    let read = |path: &str| world.get(&format!("{path}oauth_token={}", world.token)).1;
    let mut parts = vec![
        world.control("GET", "log", &Value::Null).1,
        world.control("GET", "fault", &Value::Null).1,
        read("/v2/account/info?download_token=1&"),
        read("/v2/config?"),
    ];
    for folder in [0, 101, 102, 103] {
        parts.push(read(&format!("/v2/files/list?parent_id={folder}&")));
    }
    let text = Value::from(parts).to_string();
    let name = world.token.strip_suffix("-token").unwrap();
    text.replace(&world.url, "URL").replace(name, "NAME")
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
    assert!(view(&used).contains("2030-02-03T04:05:06"));
    reset(&used);
    let _ = video.read_to_end(&mut bytes);
    assert!(bytes.len() < VIDEO.len() / 2, "{}", bytes.len());

    let fresh = putemu.world(&json!({}));
    assert_eq!(view(&used), view(&fresh));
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
        putemu.fault(&json!({ "operation": "files.start-from.set", "effect": effect, "times": 1 }));
        thread::scope(|scope| {
            let waiting = scope.spawn(|| set_position(&putemu));
            putemu.wait_for_fault("times", 0);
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
fn a_write_that_arrives_half_before_the_reset_does_not_land() {
    let putemu = Putemu::start(&[]);
    let mut late = putemu.open(
        "POST /v2/files/1001/start-from/set HTTP/1.1\r\nHost: 127.0.0.1\r\n\
         Authorization: Bearer putemu-token\r\nContent-Type: application/json\r\n\
         Content-Length: 11\r\nConnection: close\r\n\r\n{\"time\"",
    );
    late.flush().unwrap();
    assert_eq!(position(&putemu), 0);
    reset(&putemu);
    let _ = late.write_all(b":30}");
    let mut reply = String::new();
    let _ = late.read_to_string(&mut reply);
    assert!(reply.starts_with("HTTP/1.1 503"), "{reply}");
    assert_eq!(position(&putemu), 0);
    assert_eq!(putemu.log(&[]).len(), 1);
}
