mod common;

use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use common::{Putemu, run};
use serde_json::{Value, json};

/// What a person does on a TV: sign in, browse, watch a part and come back.
fn journey(world: &Putemu) {
    let now = json!({ "now": "2030-02-03T04:05:06Z" });
    assert_eq!(world.control("POST", "clock", &now).0, 200);
    let (_, code) = world.get("/v2/oauth2/oob/code?app_id=1");
    let code = code["code"].as_str().unwrap();
    assert!(world.run(&["approve", code]).status.success());
    let (_, checked) = world.get(&format!("/v2/oauth2/oob/code/{code}"));
    let token = format!("oauth_token={}", checked["oauth_token"].as_str().unwrap());

    for folder in [0, 101] {
        let list = format!("/v2/files/list?parent_id={folder}&{token}");
        assert_eq!(world.get(&list).0, 200);
    }
    let once = json!({ "operation": "files.hls", "effect": { "status": 503 }, "times": 1 });
    world.fault(&once);
    let video = format!("/v2/files/1001/hls/media.m3u8?{token}");
    assert_eq!((world.get(&video).0, world.get(&video).0), (503, 200));
    assert_eq!(world.get(&format!("/stream/1001?{token}")).0, 200);
    let set = format!("/v2/files/1001/start-from/set?{token}");
    assert_eq!(world.send("POST", &set, &[], r#"{"time":30}"#).0, 200);
    let config = format!("/v2/config/theme?{token}");
    assert_eq!(
        world.send("PUT", &config, &[], r#"{"value":"dark"}"#).0,
        200
    );
    assert_eq!(world.get("/v2/nothing").0, 501);
}

/// Makes the same second world every time, so only its neighbor differs.
fn second_world(putemu: &Putemu) -> String {
    let world = putemu.world(&json!({}));
    journey(&world);
    world.view()
}

#[test]
fn a_journey_is_the_same_next_to_a_world_full_of_faults() {
    let alone = second_world(&Putemu::start(&[]));
    assert!(alone.contains("2030-02-03T04:05:06") && alone.contains("dark"));

    let broken = Putemu::start(&[]);
    let operations = run(&["--json", "operations"]).stdout;
    let effects = [
        json!({ "status": 503 }),
        json!({ "delay_ms": 5 }),
        json!({ "cut_after": 10 }),
        json!({ "stall_after": 10 }),
        json!("lose_reply"),
        json!("hold"),
    ];
    let mut effects = effects.iter().cycle();
    let mut paths = Vec::new();
    for line in String::from_utf8(operations).unwrap().lines() {
        let operation: Value = serde_json::from_str(line).unwrap();
        broken.fault(&json!({ "operation": operation["name"], "effect": effects.next() }));
        if operation["method"] == "GET" {
            let path = operation["path"].as_str().unwrap();
            let path = path.replace("{id}", "1001").replace(['{', '}'], "");
            paths.push(format!("{path}?oauth_token={}", broken.token));
        }
    }
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        for path in &paths {
            let (broken, done) = (&broken, &done);
            scope.spawn(move || {
                let address = broken.url.strip_prefix("http://").unwrap();
                let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
                let mut open = Vec::new();
                // This many connections at once can fail on a busy machine.
                while !done.load(Ordering::Relaxed) && open.len() < 50 {
                    if let Ok(mut stream) = TcpStream::connect(address) {
                        let _ = stream.write_all(request.as_bytes());
                        open.push(stream);
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            });
        }
        let next_to_faults = std::panic::catch_unwind(|| second_world(&broken));
        done.store(true, Ordering::Relaxed);
        assert_eq!(next_to_faults.unwrap(), alone);
    });
    assert!(!broken.log(&[]).is_empty());
}
