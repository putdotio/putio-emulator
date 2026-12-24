mod common;

use common::Putemu;
use serde_json::{Value, json};

const VIDEO_PATH: &str = "/v2/files/1001";

/// The answer, where it sends the client, and the text of what is there.
fn read(url: &str) -> (u16, String, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .build()
        .into();
    let mut reply = agent.get(url).call().unwrap();
    let location = reply.headers().get("location");
    let location = location.map_or("", |value| value.to_str().unwrap());
    let (status, location) = (reply.status().as_u16(), location.to_owned());
    let bytes = reply.body_mut().read_to_vec().unwrap();
    (status, location, String::from_utf8_lossy(&bytes).into())
}

fn length(url: &str) -> usize {
    let mut reply = ureq::get(url).call().unwrap();
    reply.body_mut().read_to_vec().unwrap().len()
}

#[test]
fn every_link_to_a_video_gives_the_video() {
    let putemu = Putemu::start(&[]);
    let link = |name: &str| format!("{}{VIDEO_PATH}/{name}?oauth_token=putemu-token", putemu.url);
    let (status, download, _) = read(&link("download"));
    assert_eq!(status, 302);
    assert_eq!(length(&download), common::VIDEO.len());

    let path = format!("{VIDEO_PATH}/url?oauth_token=putemu-token");
    let url = putemu.get(&path).1["url"].clone();
    assert_eq!(length(url.as_str().unwrap()), common::VIDEO.len());

    let (status, _, playlist) = read(&link("xspf"));
    assert_eq!(status, 200);
    assert_eq!(locations(&playlist).len(), 1);
    assert_eq!(length(&locations(&playlist)[0]), common::VIDEO.len());
}

fn locations(playlist: &str) -> Vec<String> {
    let parts = playlist.split("<location>").skip(1);
    let urls = parts.map(|part| part.split_once("</location>").unwrap().0);
    urls.map(|url| url.replace("&amp;", "&")).collect()
}

#[test]
fn the_playlist_of_a_folder_has_its_own_videos() {
    let putemu = Putemu::start(&[]);
    let path = |id: u64| format!("/v2/files/{id}/xspf?oauth_token=putemu-token");
    let (_, _, playlist) = read(&format!("{}{}", putemu.url, path(103)));
    let videos = locations(&playlist);
    assert_eq!(videos.len(), 2);
    for video in videos {
        assert_eq!(length(&video), common::VIDEO.len());
    }
    assert_eq!(putemu.get(&path(102)).0, 404);
}

#[test]
fn a_form_saves_and_clears_the_position() {
    let putemu = Putemu::start(&[]);
    let headers = [("authorization", "Bearer putemu-token")];
    let path = format!("{VIDEO_PATH}/start-from");
    let position = || {
        let (_, body) = putemu.get(&format!("{path}?oauth_token=putemu-token"));
        body["start_from"].clone()
    };
    let save = |body: Value| putemu.send("POST", &path, &headers, &body.to_string()).0;
    assert_eq!((save(json!({ "time": 42 })), position()), (200, json!(42)));
    assert_eq!((save(json!({ "time": -1 })), position()), (400, json!(42)));
    let clear = format!("{path}/delete");
    assert_eq!(putemu.send("POST", &clear, &headers, "").0, 200);
    assert_eq!(position(), json!(0));
}

#[test]
fn a_list_keeps_its_content_type_on_the_next_page() {
    let putemu = Putemu::start(&[]);
    let headers = [("authorization", "Bearer putemu-token")];
    let folder = json!({ "name": "Extras", "parent_id": 103 }).to_string();
    let (status, _) = putemu.send("POST", "/v2/files/create-folder", &headers, &folder);
    assert_eq!(status, 200);
    let list = "/v2/files/list?parent_id=103&per_page=1&content_type=video/mp4";
    let (_, first) = putemu.get(&format!("{list}&oauth_token=putemu-token"));
    let body = json!({ "cursor": first["cursor"] }).to_string();
    let (_, second) = putemu.send("POST", "/v2/files/list/continue", &headers, &body);
    let id = |body: &Value| body["files"][0]["id"].clone();
    assert_eq!((id(&first), id(&second)), (json!(1003), json!(1004)));
    assert_eq!(second["cursor"], Value::Null);
    let (_, plain) = putemu.get(&format!("{list}&no_cursor=1&oauth_token=putemu-token"));
    assert_eq!(plain["cursor"], Value::Null);
}

#[test]
fn a_watched_video_keeps_its_position() {
    let putemu = Putemu::start(&[]);
    let headers = [("authorization", "Bearer putemu-token")];
    let send = |path: &str, body: Value| {
        let (status, body) = putemu.send("POST", path, &headers, &body.to_string());
        (status, body["error_type"].clone())
    };
    let start_from = format!("{VIDEO_PATH}/start-from");
    let position = || {
        let (_, body) = putemu.get(&format!("{start_from}?oauth_token=putemu-token"));
        body["start_from"].clone()
    };
    let save = || send(&start_from, json!({ "time": 42 }));
    let mark = |watched: bool| {
        let body = json!({ "file_ids": "1001", "watched": watched });
        send("/v2/files/watch-status", body)
    };
    let set = |name: &str, value: bool| send("/v2/account/settings", json!({ name: value })).0;
    let fine = (200, Value::Null);
    assert_eq!((mark(true), position()), (fine.clone(), json!(1)));
    assert_eq!(
        (save(), mark(true), position()),
        (fine.clone(), fine.clone(), json!(42))
    );
    assert_eq!((mark(false), position()), (fine.clone(), json!(0)));

    save();
    assert_eq!(set("use_start_from", false), 200);
    let disabled = (400, json!("FEATURE_DISABLED"));
    for refused in [save(), mark(true), mark(false)] {
        assert_eq!(refused, disabled);
    }
    assert_eq!(position(), json!(42));
    assert_eq!(send(&format!("{start_from}/delete"), json!({})), fine);
    assert_eq!(position(), json!(0));

    assert_eq!(set("use_start_from", true), 200);
    let ids = json!({ "file_ids": "1001" });
    for clears_from_trash in [false, true] {
        save();
        if clears_from_trash {
            assert_eq!(send("/v2/files/delete", ids.clone()), fine);
        }
        assert_eq!(set("start_from", false), 200);
        if clears_from_trash {
            assert_eq!(send("/v2/trash/restore", ids.clone()), fine);
        }
        assert_eq!(position(), json!(0));
    }

    assert_eq!(set("hide_subtitles", true), 200);
    let master = format!("{VIDEO_PATH}/hls/media.m3u8?oauth_token=putemu-token");
    let (_, _, playlist) = read(&format!("{}{master}", putemu.url));
    assert!(playlist.contains("DEFAULT=NO") && !playlist.contains("DEFAULT=YES"));
}
