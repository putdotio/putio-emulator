use std::io::{ErrorKind, Read};
use std::thread;
use std::time::{Duration, Instant};

use crate::common::{Putemu, STEADY, VIDEO, names, rest};
use serde_json::{Value, json};

const LIST: &str = "/v2/files/list?oauth_token=putemu-token";
const POSITION: &str = "/v2/files/1001/start-from?oauth_token=putemu-token";
const SET_POSITION: &str = "/v2/files/1001/start-from/set?oauth_token=putemu-token";

fn video(putemu: &Putemu, effect: &Value) {
    putemu.fault(&json!({ "operation": "media.content", "effect": effect }));
}

fn set_position(putemu: &Putemu) -> u16 {
    putemu.send("POST", SET_POSITION, &[], r#"{"time":30}"#).0
}

fn position(putemu: &Putemu) -> Value {
    putemu.get(POSITION).1["start_from"].clone()
}

#[test]
fn an_error_acts_on_its_operation_as_often_as_asked() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "status": 503 });
    putemu.fault(&json!({ "operation": "files.list", "effect": effect, "times": 2 }));
    let (status, error) = putemu.get(LIST);
    assert_eq!(
        (status, &error["error_type"]),
        (503, &json!("PUTEMU_FAULT"))
    );
    assert_eq!(putemu.get(POSITION).0, 200);
    assert_eq!((putemu.get(LIST).0, putemu.get(LIST).0), (503, 200));
    assert_eq!(putemu.log(&[])[0]["status"], 503);

    putemu.fault(&json!({ "operation": "files.list", "effect": { "status": 500 } }));
    putemu.fault(&json!({ "operation": "files.list", "effect": { "status": 502 } }));
    assert_eq!((putemu.get(LIST).0, putemu.get(LIST).0), (502, 502));
    assert_eq!(putemu.control("POST", "fault/clear", &Value::Null).0, 200);
    assert_eq!(putemu.get(LIST).0, 200);
}

#[test]
fn an_unreachable_file_has_its_own_hls_error() {
    let world = Putemu::start(&[]);
    let output = world.run(&[
        "fault",
        "files.hls",
        "file_not_reachable",
        "--file",
        "1001",
        "--times",
        "1",
    ]);
    assert!(output.status.success(), "{output:?}");
    let (status, error) = world.get("/v2/files/1001/hls/media.m3u8?oauth_token=putemu-token");
    assert_eq!(status, 503);
    assert_eq!(error["status"], "ERROR");
    assert_eq!(error["status_code"], 503);
    assert_eq!(error["error_type"], "FILE_NOT_REACHABLE");
    assert!(master(&world, 1001).starts_with("#EXTM3U"));
    let invalid = json!({"operation": "files.list", "effect": "file_not_reachable"});
    assert_eq!(world.control("POST", "fault", &invalid).0, 400);
}

#[test]
fn status_faults_can_send_retry_after() {
    let putemu = Putemu::start(&[]);
    let list = || STEADY.get(format!("{}{LIST}", putemu.url)).call().unwrap();
    putemu.fault(&json!({
        "operation": "files.list", "effect": {"status": 429}, "retry_after_seconds": 60, "times": 1
    }));
    let mut reply = list();
    assert_eq!(reply.status(), 429);
    assert_eq!(reply.headers()["retry-after"], "60");
    let error: Value = serde_json::from_slice(&reply.body_mut().read_to_vec().unwrap()).unwrap();
    assert_eq!(error["error_type"], "PUTEMU_FAULT");
    assert_eq!(putemu.log(&[])[0]["fault"], json!({"status": 429}));
    let next = list();
    assert_eq!(next.status(), 200);
    assert!(!next.headers().contains_key("retry-after"));

    let output = putemu.run(&[
        "fault",
        "files.list",
        "status=503",
        "--retry-after-seconds",
        "0",
        "--times",
        "1",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(list().headers()["retry-after"], "0");
    putemu.fault(&json!({"operation": "files.list", "effect": {"status": 429}}));
    assert!(!list().headers().contains_key("retry-after"));
}

#[test]
fn retry_after_needs_a_status_and_whole_seconds() {
    let putemu = Putemu::start(&[]);
    for (effect, seconds) in [
        (json!("hold"), json!(0)),
        (json!({"status": 200}), json!(1)),
        (json!({"status": 429}), json!(-1)),
        (json!({"status": 429}), json!(1.5)),
        (json!({"status": 429}), json!("60")),
    ] {
        let fault =
            json!({"operation": "files.list", "effect": effect, "retry_after_seconds": seconds});
        assert_eq!(putemu.control("POST", "fault", &fault).0, 400, "{fault}");
    }
}

#[test]
fn the_commands_break_and_reset() {
    let putemu = Putemu::start(&[]);
    for (effect, status) in [("status=503", 503), ("delay_ms=1", 200)] {
        let output = putemu.run(&["fault", "files.list", effect, "--times", "1"]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!((putemu.get(LIST).0, putemu.get(LIST).0), (status, 200));
    }
    for effect in ["status=many", "status=200", "nothing"] {
        let output = putemu.run(&["fault", "files.list", effect]);
        assert!(!output.status.success(), "{effect}");
    }
    putemu.run(&["fault", "files.list", "lose_reply"]);
    assert!(putemu.run(&["reset"]).status.success());
    assert_eq!(putemu.get(LIST).0, 200);
    assert_eq!(putemu.log(&[]).len(), 1);
}

#[test]
fn a_wrong_fault_is_refused() {
    let putemu = Putemu::start(&[]);
    for fault in [
        json!({ "operation": "files.nope", "effect": "hold" }),
        json!({ "operation": "files.list", "effect": { "status": 200 } }),
        json!({ "operation": "files.list", "effect": { "bytes_per_second": 0 } }),
        json!({ "operation": "files.list", "effect": "hold", "time": 1 }),
        json!({ "operation": "files.list" }),
    ] {
        assert_eq!(putemu.control("POST", "fault", &fault).0, 400, "{fault}");
    }
    assert_eq!(putemu.get(LIST).0, 200);
}

#[test]
fn a_delay_comes_before_the_reply() {
    let putemu = Putemu::start(&[]);
    putemu.fault(&json!({ "operation": "files.list", "effect": { "delay_ms": 300 } }));
    let start = Instant::now();
    assert_eq!(putemu.get(LIST).0, 200);
    assert!(start.elapsed() >= Duration::from_millis(300));
}

#[test]
fn a_slow_link_takes_its_time_and_loses_nothing() {
    let putemu = Putemu::start(&[]);
    video(&putemu, &json!({ "bytes_per_second": VIDEO.len() * 2 }));
    let start = Instant::now();
    let mut bytes = vec![0; VIDEO.len()];
    putemu.open_video().read_exact(&mut bytes).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(450));
    assert!(bytes == VIDEO);
}

#[test]
fn a_cut_reply_ends_early() {
    let putemu = Putemu::start(&[]);
    for limit in [0, 1000, 300_000] {
        video(&putemu, &json!({ "cut_after": limit }));
        let mut bytes = Vec::new();
        let _ = putemu.open_video().read_to_end(&mut bytes);
        assert!(bytes == VIDEO[..limit], "{} of {limit}", bytes.len());
    }
}

#[test]
fn a_stalled_reply_stays_open_and_silent() {
    let putemu = Putemu::start(&[]);
    video(&putemu, &json!({ "stall_after": 1000 }));
    let mut stream = putemu.open_video();
    let mut bytes = [0; 1000];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, VIDEO[..1000]);
    let silence = Some(Duration::from_millis(300));
    stream.set_read_timeout(silence).unwrap();
    let error = stream.read(&mut bytes).unwrap_err().kind();
    assert!(matches!(error, ErrorKind::WouldBlock | ErrorKind::TimedOut));
}

#[test]
fn a_changed_byte_is_the_only_difference() {
    let putemu = Putemu::start(&[]);
    video(&putemu, &json!({ "change_byte": 70_000 }));
    let mut bytes = vec![0; VIDEO.len()];
    putemu.open_video().read_exact(&mut bytes).unwrap();
    let changed: Vec<_> = (0..bytes.len())
        .filter(|i| bytes[*i] != VIDEO[*i])
        .collect();
    assert_eq!(changed, [70_000]);
}

#[test]
fn a_lost_reply_still_does_its_work() {
    let putemu = Putemu::start(&[]);
    putemu.fault(&json!({ "operation": "files.start-from.set", "effect": "lose_reply" }));
    let body = r#"{"time":30}"#;
    let mut stream = putemu.open(&format!(
        "POST {SET_POSITION} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    assert_eq!(String::from_utf8(reply).unwrap(), "");
    assert_eq!(position(&putemu), 30);
}

/// The headers of a video reply, without its bytes.
fn head(putemu: &Putemu) -> String {
    let path = putemu.video.strip_prefix(&putemu.url).unwrap();
    let request = format!("HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    let mut reply = String::new();
    putemu.open(&request).read_to_string(&mut reply).unwrap();
    reply
}

#[test]
fn a_reply_without_a_body_gets_lost_but_not_cut() {
    let putemu = Putemu::start(&[]);
    let video = |effect: Value| {
        let fault = json!({ "operation": "media.content", "effect": effect, "times": 1 });
        putemu.fault(&fault);
    };
    let state = || putemu.control("GET", "fault", &Value::Null).1["faults"].clone();
    video(json!("lose_reply"));
    assert_eq!(head(&putemu), "");
    assert!(head(&putemu).starts_with("HTTP/1.1 200"));

    for effect in [
        json!({ "cut_after": 0 }),
        json!({ "stall_after": 0 }),
        json!({ "bytes_per_second": 1 }),
        json!({ "change_byte": 0 }),
    ] {
        video(effect.clone());
        assert!(head(&putemu).starts_with("HTTP/1.1 200"), "{effect}");
        assert_eq!(
            (&state()[0]["times"], &state()[0]["acted"]),
            (&json!(1), &json!(0))
        );
    }
    video(json!({ "cut_after": VIDEO.len() }));
    let mut bytes = vec![0; VIDEO.len()];
    putemu.open_video().read_exact(&mut bytes).unwrap();
    assert_eq!(state()[0]["acted"], 0);
    putemu.fault(&json!({ "operation": "media.content", "effect": { "cut_after": 9 } }));
    let _ = putemu.open_video().read_to_end(&mut bytes);
    assert_eq!(state()[0]["acted"], 1);
}

#[test]
fn faults_of_a_situation_act_in_their_order() {
    let putemu = Putemu::start(&[]);
    let fault =
        |effect: Value| json!({ "operation": "media.content", "effect": effect, "times": 1 });
    let faults = [
        fault(json!({ "cut_after": 9 })),
        fault(json!({ "status": 503 })),
        fault(json!("lose_reply")),
    ];
    let world = putemu.world(&json!({ "situation": { "faults": faults } }));
    let left = || {
        let faults = world.control("GET", "fault", &Value::Null).1["faults"].clone();
        faults.as_array().unwrap().len()
    };
    assert!(head(&world).starts_with("HTTP/1.1 200"));
    assert_eq!(
        left(),
        3,
        "a HEAD has no bytes to cut, so the cut still waits"
    );
    let mut bytes = Vec::new();
    let _ = world.open_video().read_to_end(&mut bytes);
    assert_eq!(bytes, VIDEO[..9]);
    assert!(head(&world).starts_with("HTTP/1.1 503"));
    assert_eq!(head(&world), "");
    assert!(head(&world).starts_with("HTTP/1.1 200"));
}

#[test]
fn a_held_request_waits_for_its_release() {
    let putemu = Putemu::start(&[]);
    let hold = json!({ "operation": "files.start-from.set", "effect": "hold", "times": 1 });
    let release = json!({ "operation": "files.start-from.set" });
    for (name, body, reply) in [
        ("fault/release", &release, json!({ "released": 1 })),
        ("fault/clear", &Value::Null, json!({ "done": true })),
    ] {
        putemu.send("POST", SET_POSITION, &[], r#"{"time":0}"#);
        putemu.fault(&hold);
        thread::scope(|scope| {
            let held = scope.spawn(|| set_position(&putemu));
            putemu.wait_for_fault("waiting", 1);
            assert_eq!(position(&putemu), 0);
            assert_eq!(putemu.control("POST", name, body), (200, reply));
            assert_eq!(held.join().unwrap(), 200);
        });
        assert_eq!(position(&putemu), 30);
        assert_eq!(set_position(&putemu), 200);
    }
}

#[test]
fn a_held_reply_arrives_with_old_content() {
    let putemu = Putemu::start(&[]);
    let hold = json!({ "operation": "files.list", "effect": "hold_reply", "times": 1 });
    putemu.fault(&hold);
    thread::scope(|scope| {
        let old = scope.spawn(|| putemu.read("/v2/files/list?parent_id=0").1);
        putemu.wait_for_fault("waiting", 1);
        let film = json!({ "file_ids": "101" });
        assert_eq!(putemu.post("/v2/files/delete", &film).0, 200);
        let release = json!({ "operation": "files.list" });
        let released = putemu.control("POST", "fault/release", &release).1;
        assert_eq!(released, json!({ "released": 1 }));
        assert_eq!(names(&old.join().unwrap()), ["Films", "Shows"]);
    });
    assert_eq!(putemu.names(0), ["Shows"]);
}

#[test]
fn a_new_fault_leaves_a_held_request_alone() {
    let name = "files.start-from.set";
    for times in [json!(1), Value::Null] {
        let putemu = Putemu::start(&[]);
        putemu.fault(&json!({ "operation": name, "effect": "hold", "times": times }));
        thread::scope(|scope| {
            let held = scope.spawn(|| set_position(&putemu));
            putemu.wait_for_fault("waiting", 1);
            putemu.fault(&json!({ "operation": name, "effect": { "status": 503 } }));
            assert_eq!(set_position(&putemu), 503);
            assert_eq!(position(&putemu), 0);
            let release = json!({ "operation": name });
            let released = putemu.control("POST", "fault/release", &release).1;
            assert_eq!(released, json!({ "released": 1 }));
            assert_eq!(held.join().unwrap(), 200);
        });
        assert_eq!(position(&putemu), 30);
    }
}

#[test]
fn a_part_of_a_file_is_only_that_part() {
    let putemu = Putemu::start(&[]);
    let mut reply = ureq::get(&putemu.video)
        .header("range", "bytes=1000-1999")
        .call()
        .unwrap();
    assert_eq!(reply.status(), 206);
    let expected = format!("bytes 1000-1999/{}", VIDEO.len());
    assert_eq!(reply.headers()["content-range"], expected.as_str());
    let bytes = reply.body_mut().read_to_vec().unwrap();
    assert!(bytes == VIDEO[1000..2000]);
}

#[test]
fn the_log_names_the_fault_that_acted() {
    let putemu = Putemu::start(&[]);
    for effect in [
        json!("lose_reply"),
        json!({ "status": 503 }),
        json!({ "delay_ms": 1 }),
        json!({ "cut_after": 9 }),
        json!({ "change_byte": 9 }),
        json!({ "bytes_per_second": 100_000_000 }),
        json!({ "cut_after": VIDEO.len() }),
    ] {
        putemu.control("POST", "reset", &Value::Null);
        let fault = json!({ "operation": "media.content", "effect": effect, "times": 1 });
        putemu.fault(&fault);
        let path = putemu.video.strip_prefix(&putemu.url).unwrap();
        for _ in 0..2 {
            let request =
                format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            rest(putemu.open(&request));
        }
        let named: Vec<_> = putemu
            .log(&[])
            .iter()
            .map(|entry| entry["fault"].clone())
            .collect();
        let acts = effect != json!({ "cut_after": VIDEO.len() });
        let first = if acts { effect } else { Value::Null };
        assert_eq!(named, [first, Value::Null]);
    }
}

#[test]
fn a_cut_waits_for_a_request_that_reaches_it() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "cut_after": VIDEO.len() - 1 });
    putemu.fault(&json!({ "operation": "media.content", "effect": "hold_reply", "times": 1 }));
    thread::scope(|scope| {
        let held = scope.spawn(|| head(&putemu));
        putemu.wait_for_fault("waiting", 1);
        putemu.fault(&json!({ "operation": "media.content", "effect": effect, "times": 1 }));
        let release = json!({ "operation": "media.content" });
        putemu.control("POST", "fault/release", &release);
        assert!(held.join().unwrap().starts_with("HTTP/1.1 200"));
    });
    assert!(head(&putemu).starts_with("HTTP/1.1 200"));
    assert_eq!(rest(putemu.open_video()).len(), VIDEO.len() - 1);
    assert_eq!(putemu.log(&[]).last().unwrap()["fault"], effect);
}

#[test]
fn a_fault_does_not_hide_an_unknown_field() {
    let putemu = Putemu::start(&[]);
    putemu.fault(&json!({ "operation": "files.delete", "effect": { "status": 500 } }));
    let body = json!({ "file_ids": "1001", "invented": "1" });
    assert_eq!(putemu.post("/v2/files/delete", &body).0, 500);
    assert_eq!(putemu.log(&[])[0]["unknown_options"], json!(["invented"]));
}

fn body(url: &str) -> String {
    ureq::get(url)
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap()
}

fn addresses(text: &str) -> Vec<String> {
    let parts = text.split(['"', '\n']);
    parts
        .filter(|part| part.starts_with("http"))
        .map(str::to_owned)
        .collect()
}

fn master(world: &Putemu, file: u64) -> String {
    let token = &world.token;
    let path = format!(
        "{}/v2/files/{file}/hls/media.m3u8?oauth_token={token}",
        world.url
    );
    body(&path)
}

/// Plays like a client: the stream, its playlist and then the segments.
fn segments(world: &Putemu, file: u64) -> Vec<String> {
    addresses(&body(&addresses(&master(world, file))[0]))
}

fn audio_segments(world: &Putemu, file: u64, track: usize) -> Vec<String> {
    let playlist = addresses(&master(world, file))
        .into_iter()
        .find(|url| url.contains(&format!("/index-a{track}.m3u8")))
        .unwrap();
    addresses(&body(&playlist))
}

fn status_of(world: &Putemu, url: &str) -> u16 {
    world.get(url.strip_prefix(&world.url).unwrap()).0
}

#[test]
fn one_segment_fails_and_its_neighbors_play() {
    let putemu = Putemu::start(&[]);
    let output = putemu.run(&[
        "fault",
        "media.hls.segment",
        "status=404",
        "--file",
        "1001",
        "--segment",
        "3",
        "--times",
        "1",
    ]);
    assert!(output.status.success(), "{output:?}");
    let urls = segments(&putemu, 1001);
    let play = || -> Vec<u16> { urls.iter().map(|url| status_of(&putemu, url)).collect() };
    let mut broken = vec![200; urls.len()];
    broken[2] = 404;
    assert_eq!(play(), broken);
    assert_eq!(play(), vec![200; urls.len()]);
    let log = putemu.log(&[]);
    let named: Vec<_> = log
        .iter()
        .filter(|entry| !entry["fault"].is_null())
        .collect();
    assert_eq!(named.len(), 1);
    assert_eq!(
        (&named[0]["file"], &named[0]["segment"]),
        (&json!(1001), &json!(3))
    );
}

#[test]
fn a_video_segment_fault_does_not_touch_the_audio_track() {
    let putemu = Putemu::start(&["--situation", "multi-audio"]);
    let video = segments(&putemu, 1001);
    let audio = audio_segments(&putemu, 1001, 1);
    assert!(audio[0].contains("/hls/stream-audio/"));
    let output = putemu.run(&[
        "fault",
        "media.hls.segment",
        "status=404",
        "--file",
        "1001",
        "--segment",
        "1",
        "--times",
        "1",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(status_of(&putemu, &audio[0]), 200);
    assert_eq!(status_of(&putemu, &video[0]), 404);
    assert_eq!(status_of(&putemu, &video[0]), 200);
}

#[test]
fn the_fault_that_names_more_comes_first() {
    let putemu = Putemu::start(&[]);
    let list = |folder: u64| putemu.read(&format!("/v2/files/list?parent_id={folder}")).0;
    let break_list = |status: u16, more: Value| {
        let mut fault = json!({ "operation": "files.list", "effect": { "status": status } });
        fault
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        putemu.fault(&fault);
    };
    break_list(500, json!({}));
    break_list(501, json!({ "file": 101, "times": 1 }));
    break_list(502, json!({ "file": 102 }));
    break_list(503, json!({ "file": 102 }));
    assert_eq!(
        [list(0), list(101), list(101), list(102)],
        [500, 501, 500, 503]
    );
    for root in ["", "?parent_id=0", "?parent_id=", "?parent_id=films"] {
        break_list(504, json!({ "file": 0, "times": 1 }));
        assert_eq!(
            putemu.read(&format!("/v2/files/list{root}")).0,
            504,
            "{root}"
        );
    }

    break_list(504, json!({ "times": 1 }));
    assert_eq!(
        [list(102), list(102)],
        [504, 200],
        "it replaces all of them"
    );
}

#[test]
fn a_fault_names_only_what_a_request_can_name() {
    let putemu = Putemu::start(&[]);
    for (operation, more, reason) in [
        (
            "account.info",
            json!({ "file": 1001 }),
            "does not name one file",
        ),
        (
            "transfers.details",
            json!({ "file": 1 }),
            "does not name one file",
        ),
        ("files.hls", json!({ "segment": 1 }), "has no segments"),
        ("media.hls.segment", json!({ "segment": 0 }), "from 1 to"),
        ("media.hls.segment", json!({ "segment": 999 }), "from 1 to"),
        (
            "media.hls.audio-segment",
            json!({ "segment": 999 }),
            "from 1 to",
        ),
        (
            "media.hls.subtitle-segment",
            json!({ "segment": 2 }),
            "from 1 to 1",
        ),
    ] {
        let mut fault = json!({ "operation": operation, "effect": "hold" });
        fault
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let (status, reply) = putemu.control("POST", "fault", &fault);
        assert_eq!(status, 400, "{operation}");
        let error = reply["error"].as_str().unwrap();
        assert!(error.contains(reason), "{operation}: {error}");
    }
    for operation in [
        "media.content",
        "files.details",
        "media.hls.subtitles",
        "media.hls.audio",
        "media.hls.audio-segment",
    ] {
        putemu.fault(&json!({ "operation": operation, "effect": "hold", "file": 1001 }));
    }
}
