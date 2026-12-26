use crate::common::Putemu;
use serde_json::{Value, json};

fn info(world: &Putemu) -> Value {
    let path = format!("/v2/account/info?oauth_token={}", world.token);
    world.get(&path).1["info"].clone()
}

fn status(world: &Putemu, path: &str) -> u16 {
    world.get(&format!("{path}?oauth_token={}", world.token)).0
}

const HLS: &str = "/v2/files/1001/hls/media.m3u8";

#[test]
fn an_expired_account_loses_its_files_soon() {
    let putemu = Putemu::start(&["--situation", "expired-account"]);
    let now = json!({ "now": "2026-01-05T12:00:00Z" });
    putemu.control("POST", "clock", &now);
    let expired = info(&putemu);
    assert_eq!(expired["account_status"], "inactive");
    assert_eq!(expired["account_active"], false);
    assert_eq!(expired["files_will_be_deleted_at"], "2026-01-28T12:00:00");

    let world = putemu.world(&json!({}));
    let normal = info(&world);
    assert_eq!(normal["account_status"], "active");
    assert_eq!(normal["account_active"], true);
    assert_eq!(normal["files_will_be_deleted_at"], Value::Null);
}

#[test]
fn a_lost_file_shows_in_lists_but_has_no_content() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({ "situation": "lost-file" }));
    let list = format!("/v2/files/list?parent_id=101&oauth_token={}", world.token);
    let files = world.get(&list).1["files"].to_string();
    assert!(files.contains("\"id\":1001"), "{files}");
    for path in [
        HLS,
        "/v2/files/1001/stream",
        "/stream/1001",
        "/hls/playlist/video-1001/index-v1-a1.m3u8",
        "/hls/playlist/video-1001/iframes-v1-a1.m3u8",
        "/hls/playlist/audio-1001/index-a1.m3u8",
        "/hls/playlist/audio-1001/index-a2.m3u8",
        "/hls/stream-audio/audio-1001/seg-1-a1.ts",
    ] {
        let (status, error) = world.get(&format!("{path}?oauth_token={}", world.token));
        assert_eq!(status, 410, "{path}");
        assert_eq!(error["error_type"], "FILE_LOST");
        assert_eq!(error["extra"]["file_id"], 1001);
    }
}

#[test]
fn one_503_comes_back_after_a_reset() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({ "situation": "one-503" }));
    for _ in 0..2 {
        assert_eq!([status(&world, HLS), status(&world, HLS)], [503, 200]);
        world.control("POST", "reset", &Value::Null);
    }
}

#[test]
fn a_situation_comes_from_a_file_or_from_a_test() {
    let file = std::env::temp_dir().join(format!("putemu-{}.json", std::process::id()));
    std::fs::write(&file, r#"{"lost_files": [1001]}"#).unwrap();
    let path = file.to_str().unwrap();
    let putemu = Putemu::start(&["--situation", path]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(status(&putemu, HLS), 410);

    let world = putemu.world(&json!({ "situation": { "account": { "status": "stranger" } } }));
    assert_eq!(info(&world)["account_status"], "stranger");
    assert_eq!(status(&world, HLS), 200);

    for (wrong, reason) in [
        (
            json!("nothing"),
            "expired-account, lost-file, multi-audio, one-503",
        ),
        (json!("Cargo.toml"), "is not a file or a situation"),
        (json!({ "lost_file": [1001] }), "unknown field"),
    ] {
        let body = json!({ "situation": wrong });
        let (status, error) = putemu.control("POST", "world", &body);
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains(reason), "{error}");
    }
}
