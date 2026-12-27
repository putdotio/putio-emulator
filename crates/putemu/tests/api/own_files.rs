use crate::common::{Putemu, names};
use serde_json::{Value, json};

#[test]
fn only_explicit_pages_have_cursors() {
    let putemu = Putemu::start(&[]);
    let files: Vec<_> = (1..=778)
        .map(|id| json!({"id": id, "name": format!("Tide {id}.mp4")}))
        .collect();
    let world = putemu.world(&json!({"situation": {"files": files}}));
    for path in ["/v2/files/list?parent_id=0", "/v2/files/search?query=tide"] {
        let body = world.read(path).1;
        assert_eq!(body["total"], 778);
        assert_eq!(body.get("cursor"), Some(&Value::Null));
        let first = world.read(&format!("{path}&per_page=1")).1;
        assert!(first["cursor"].is_string());
    }
}

fn situation() -> Value {
    json!({ "situation": { "files": [
        { "id": 10, "name": "Films", "sort_by": "DATE_DESC", "files": [
            { "id": 11, "name": "Dunes.mp4", "start_from": 30, "created_at": "2026-01-02T12:00:00" },
            { "id": 12, "name": "Dunes.en.srt",
              "text": "1\n00:00:00,000 --> 00:00:09,000\nSand\n",
              "language": { "code": "en", "name": "English" } },
            { "id": 14, "name": "Dunes.zu.srt",
              "language": { "code": "zu", "name": "Zulu", "default": true } },
            { "id": 13, "name": "Dunes.tr.srt",
              "text": "1\n00:00:00,000 --> 00:00:09,000\nKum\n",
              "language": { "code": "tr", "name": "Turkish", "default": true } },
        ] },
        { "id": 9000, "name": "Tide.mp4", "shared_by": "kim",
          "created_at": "2026-01-02T12:00:00", "updated_at": "2026-01-03T12:00:00" },
    ] } })
}

fn text(world: &Putemu, path: &str) -> String {
    let url = format!("{}{path}&oauth_token={}", world.url, world.token);
    let mut reply = ureq::get(url).call().unwrap();
    reply.body_mut().read_to_string().unwrap()
}

#[test]
fn own_files_replace_the_sample_and_come_back_after_a_reset() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&situation());
    for _ in 0..2 {
        assert_eq!(world.names(0), ["Films", "Tide.mp4"]);
        assert_eq!(
            world.names(10),
            ["Dunes.en.srt", "Dunes.tr.srt", "Dunes.zu.srt", "Dunes.mp4"]
        );
        assert_eq!(world.read("/v2/files/1001").0, 404);
        let dunes = world.read("/v2/files/11").1["file"].clone();
        assert_eq!(dunes["start_from"], 30);
        assert_eq!(dunes["is_shared"], false);
        assert_eq!(dunes["updated_at"], "2026-01-02T12:00:00");
        let tide = world.read("/v2/files/9000").1["file"].clone();
        assert_eq!(tide["is_shared"], true);
        assert_eq!(tide["updated_at"], "2026-01-03T12:00:00");
        let made = json!({ "name": "New", "parent_id": 0 });
        let made = world.post("/v2/files/create-folder", &made).1;
        assert_eq!(made["file"]["id"], 9001);
        assert_eq!(world.control("POST", "reset", &Value::Null).0, 200);
    }
    assert_eq!(
        world.get(world.video.strip_prefix(&world.url).unwrap()).0,
        200
    );
}

#[test]
fn shared_with_distinguishes_a_new_folder_from_a_missing_one() {
    let putemu = Putemu::start(&[]);
    let folder = json!({ "name": "Archive", "parent_id": 0 });
    let made = putemu.post("/v2/files/create-folder", &folder).1;
    let id = made["file"]["id"].as_u64().unwrap();
    let path = format!("/v2/files/{id}/shared-with-v2");
    let empty = json!({ "status": "OK", "share_type": "friends", "shares": [] });
    assert_eq!(putemu.read(&path), (200, empty.clone()));
    assert_eq!(putemu.get(&path).0, 401);
    putemu.read(&format!("{path}?invented=1"));
    let unknown = putemu.log(&["--unknown"]);
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0]["unknown_options"], json!(["invented"]));

    putemu.fault(&json!({
        "operation": "sharing.shared-with-v2", "file": id, "effect": { "status": 503 }, "times": 1
    }));
    assert_eq!(putemu.read(&path).0, 503);
    assert_eq!(putemu.read(&path), (200, empty));

    let delete = json!({ "file_ids": id.to_string() });
    let deleted = putemu.post("/v2/files/delete?skip_trash=true", &delete);
    assert_eq!(deleted.0, 200);
    let (status, error) = putemu.read(&path);
    assert_eq!(status, 404);
    assert_eq!(error["status"], "ERROR");
    assert_eq!(error["error_type"], "NotFound");
    assert_eq!(error["extra"], json!({}));
    assert!(error.get("shares").is_none());
}

#[test]
fn shared_with_only_answers_for_owned_folders_below_the_root() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({ "situation": { "files": [
        { "id": 1, "name": "Notes.txt" },
        { "id": 2, "name": "Albums", "shared_by": "kim", "files": [
            { "id": 3, "name": "Summer", "files": [] }
        ] }
    ] } }));
    for id in [0, 1, 2, 3] {
        let (status, error) = world.read(&format!("/v2/files/{id}/shared-with-v2"));
        assert_eq!(status, 501);
        assert_eq!(error["error_type"], "PUTEMU_UNKNOWN_REQUEST");
    }
}

#[test]
fn a_shared_file_is_in_the_shared_list() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&situation());
    for path in [
        "/v2/files/list?parent_id=-2",
        "/v2/files/list/items-shared-with-you",
    ] {
        let list = world.read(path).1;
        assert_eq!(names(&list), ["Tide.mp4"]);
        assert_eq!(list["total"], 1);
        assert_eq!(names(&putemu.read(path).1), [""; 0]);
    }
}

#[test]
fn the_shared_list_takes_the_options_of_a_folder() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({ "situation": { "files": [
        { "id": 1, "name": "Alpha.srt", "shared_by": "kim" },
        { "id": 2, "name": "Tide.mp4", "shared_by": "kim" },
    ] } }));
    let list = |options: &str| {
        let path = "/v2/files/list/items-shared-with-you";
        world.read(&format!("{path}?{options}")).1
    };
    assert_eq!(names(&list("sort_by=NAME_DESC")), ["Tide.mp4", "Alpha.srt"]);
    assert_eq!(names(&list("content_type=video/mp4")), ["Tide.mp4"]);
    assert_eq!(names(&list("file_type=TEXT")), ["Alpha.srt"]);
    assert_eq!(list("per_page=1&no_cursor=1")["cursor"], Value::Null);
    let cursor = json!({ "cursor": list("per_page=1")["cursor"] });
    let rest = world.post("/v2/files/list/continue", &cursor).1;
    assert_eq!(names(&rest), ["Tide.mp4"]);
}

#[test]
fn a_world_can_have_no_files() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({ "situation": { "files": [] } }));
    assert_eq!(world.names(0), [""; 0]);
    assert_eq!(world.video, "");
}

#[test]
fn history_knows_what_a_friend_shared() {
    let putemu = Putemu::start(&[]);
    let events = putemu.world(&situation()).read("/v2/events/list").1["events"].clone();
    assert_eq!(events.as_array().unwrap().len(), 2);
    assert_eq!(events[0]["type"], "file_shared");
    assert_eq!(events[0]["file_name"], "Tide.mp4");
    assert_eq!(events[0]["sharing_user_name"], "kim");
    assert_eq!(events[1]["type"], "transfer_completed");
    assert_eq!(events[1]["transfer_name"], "Dunes.mp4");
}

#[test]
fn own_subtitles_have_a_language_and_a_text() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&situation());
    let reply = world.read("/v2/files/11/subtitles").1;
    let tracks = &reply["subtitles"];
    assert_eq!(tracks[0]["language"], "English");
    assert_eq!(tracks[1]["language_code"], "tr");
    assert_eq!(reply["default"], tracks[1]["key"]);
    let path = "/v2/files/11/hls/media.m3u8?subtitle_key=all";
    let playlist = text(&world, path);
    for line in [
        "LANGUAGE=\"en\",NAME=\"English - Dunes.en\",AUTOSELECT=NO,DEFAULT=NO",
        "LANGUAGE=\"tr\",NAME=\"Turkish - Dunes.tr\",AUTOSELECT=YES,DEFAULT=YES",
        "LANGUAGE=\"zu\",NAME=\"Zulu - Dunes.zu\",AUTOSELECT=NO,DEFAULT=NO",
    ] {
        assert!(playlist.contains(line), "{playlist}");
    }
    let text = text(&world, "/v2/files/11/subtitles/download-13?format=webvtt");
    assert!(text.contains("Kum"), "{text}");
}
