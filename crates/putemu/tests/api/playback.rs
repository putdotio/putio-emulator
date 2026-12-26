use std::io::Read;

use crate::common::{Putemu, VIDEO};
use serde_json::{Value, json};

const VIDEO_PATH: &str = "/v2/files/1001";

/// The answer, where it sends the client, and the text of what is there.
fn read(url: &str) -> (u16, String, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut reply = agent.get(url).call().unwrap();
    let location = reply.headers().get("location");
    let location = location.map_or("", |value| value.to_str().unwrap());
    let (status, location) = (reply.status().as_u16(), location.to_owned());
    let bytes = reply.body_mut().read_to_vec().unwrap();
    (status, location, String::from_utf8_lossy(&bytes).into())
}

fn bytes(url: &str) -> Vec<u8> {
    let mut reply = ureq::get(url).call().unwrap();
    reply.body_mut().read_to_vec().unwrap()
}

fn length(url: &str) -> usize {
    bytes(url).len()
}

#[test]
fn every_link_to_a_video_gives_the_video() {
    let putemu = Putemu::start(&[]);
    let link = |name: &str| format!("{}{VIDEO_PATH}/{name}?oauth_token=putemu-token", putemu.url);
    let (status, download, _) = read(&link("download"));
    assert_eq!(status, 302);
    assert_eq!(length(&download), VIDEO.len());

    let url = putemu.read(&format!("{VIDEO_PATH}/url")).1["url"].clone();
    assert_eq!(length(url.as_str().unwrap()), VIDEO.len());

    let (status, _, playlist) = read(&link("xspf"));
    assert_eq!(status, 200);
    assert_eq!(locations(&playlist).len(), 1);
    assert_eq!(length(&locations(&playlist)[0]), VIDEO.len());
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
        assert_eq!(length(&video), VIDEO.len());
    }
    assert_eq!(putemu.get(&path(102)).0, 404);
}

#[test]
fn a_form_saves_and_clears_the_position() {
    let putemu = Putemu::start(&[]);
    let path = format!("{VIDEO_PATH}/start-from");
    let position = || putemu.read(&path).1["start_from"].clone();
    let save = |body: Value| putemu.post(&path, &body).0;
    assert_eq!((save(json!({ "time": 42 })), position()), (200, json!(42)));
    assert_eq!((save(json!({ "time": -1 })), position()), (400, json!(42)));
    let clear = format!("{path}/delete");
    assert_eq!(putemu.post(&clear, &json!({})).0, 200);
    assert_eq!(position(), json!(0));
}

#[test]
fn a_list_keeps_its_content_type_on_the_next_page() {
    let putemu = Putemu::start(&[]);
    let folder = json!({ "name": "Extras", "parent_id": 103 });
    assert_eq!(putemu.post("/v2/files/create-folder", &folder).0, 200);
    let list = "/v2/files/list?parent_id=103&per_page=1&content_type=video/mp4";
    let (_, first) = putemu.read(list);
    let body = json!({ "cursor": first["cursor"] });
    let (_, second) = putemu.post("/v2/files/list/continue", &body);
    let id = |body: &Value| body["files"][0]["id"].clone();
    assert_eq!((id(&first), id(&second)), (json!(1003), json!(1004)));
    assert_eq!(second["cursor"], Value::Null);
    let (_, plain) = putemu.read(&format!("{list}&no_cursor=1"));
    assert_eq!(plain["cursor"], Value::Null);
}

#[test]
fn a_watched_video_keeps_its_position() {
    let putemu = Putemu::start(&[]);
    let send = |path: &str, body: Value| {
        let (status, body) = putemu.post(path, &body);
        (status, body["error_type"].clone())
    };
    let start_from = format!("{VIDEO_PATH}/start-from");
    let position = || putemu.read(&start_from).1["start_from"].clone();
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
}

/// The links in an HLS playlist.
fn urls(playlist: &str) -> Vec<String> {
    let parts = playlist.split(['"', '\n']);
    let urls = parts.filter(|part| part.starts_with("http"));
    urls.map(str::to_owned).collect()
}

/// The lengths in an HLS playlist, in order.
fn durations(playlist: &str) -> Vec<String> {
    let lines = playlist.lines();
    let lengths = lines.filter(|line| line.starts_with("#EXTINF:"));
    lengths.map(str::to_owned).collect()
}

fn master(world: &Putemu) -> String {
    read(&format!(
        "{}{VIDEO_PATH}/hls/media.m3u8?oauth_token={}",
        world.url, world.token
    ))
    .2
}

#[test]
fn the_default_master_has_no_second_audio_track() {
    let putemu = Putemu::start(&[]);
    let master = master(&putemu);
    assert!(!master.contains("TYPE=AUDIO"), "{master}");
    assert!(!master.contains("AUDIO=\"aud0\""), "{master}");
    assert_eq!(urls(&master).len(), 3, "{master}");
    let audio = format!(
        "{}/hls/playlist/audio-1001/index-a1.m3u8?oauth_token={}",
        putemu.url, putemu.token
    );
    assert_eq!(read(&audio).0, 404);
}

#[test]
fn a_world_can_offer_two_audio_tracks_that_sound_different() {
    let putemu = Putemu::start(&[]);
    let multi = putemu.world(&json!({ "situation": { "multi_audio": true } }));
    let master = master(&multi);
    let tracks: Vec<_> = master
        .lines()
        .filter(|line| line.starts_with("#EXT-X-MEDIA:TYPE=AUDIO"))
        .collect();
    assert_eq!(tracks.len(), 2, "{master}");
    assert!(master.contains("AUDIO=\"aud0\""));
    assert!(master.contains("TYPE=SUBTITLES"));
    assert!(tracks[0].contains("LANGUAGE=\"en\""), "{tracks:?}");
    assert!(tracks[0].contains("NAME=\"English\""), "{tracks:?}");
    assert!(tracks[1].contains("LANGUAGE=\"tr\""), "{tracks:?}");
    assert!(tracks[1].contains("NAME=\"Turkish\""), "{tracks:?}");
    let defaults: Vec<_> = tracks
        .iter()
        .filter(|line| line.contains("DEFAULT=YES"))
        .collect();
    assert_eq!(defaults.len(), 1, "{tracks:?}");
    assert!(defaults[0].contains("index-a1.m3u8"), "{tracks:?}");
    assert!(tracks.iter().all(|line| line.contains("GROUP-ID=\"aud0\"")));
    assert!(tracks.iter().all(|line| line.contains("AUTOSELECT=YES")));

    let playlists: Vec<_> = urls(&master)
        .into_iter()
        .filter(|url| url.contains("/index-a"))
        .collect();
    assert_eq!(playlists.len(), 2, "{master}");
    let played = |url: &str| {
        let text = read(url).2;
        let segments = urls(&text);
        assert!(!segments.is_empty(), "{text}");
        let first = bytes(&segments[0]);
        assert_eq!(first.first(), Some(&0x47), "{url}");
        (text, segments, first)
    };
    let (first_playlist, first_segments, first_tone) = played(&playlists[0]);
    let (second_playlist, second_segments, second_tone) = played(&playlists[1]);
    assert_eq!(durations(&first_playlist), durations(&second_playlist));
    assert_eq!(first_segments.len(), second_segments.len());
    assert!(first_tone != second_tone);
    assert!(first_segments[2] != second_segments[2]);
    assert_eq!(bytes(&first_segments[2]).first(), Some(&0x47));
    assert_eq!(bytes(&second_segments[2]).first(), Some(&0x47));
    assert!(first_segments[0].contains("/hls/stream-audio/"));
    assert!(!second_segments[0].contains("/hls/stream-new/"));

    let video = urls(&master)
        .into_iter()
        .find(|url| url.contains("/index-v1-a1.m3u8"))
        .unwrap();
    let video_playlist = read(&video).2;
    for text in [&video_playlist, &first_playlist, &second_playlist] {
        assert!(text.lines().any(|line| line == "#EXT-X-TARGETDURATION:10"));
    }
    let video = urls(&video_playlist);
    assert_eq!(video.len(), first_segments.len());
    assert!(video.iter().all(|segment| read(segment).0 == 200));
}

/// The links to a video with this download token, and those that they lead to.
fn links(world: &Putemu, token: &str) -> Vec<String> {
    let names = [
        "hls/media.m3u8",
        "stream",
        "subtitles/download-1002",
        "xspf",
    ];
    let mut links = names.map(|name| signed(world, name, token)).to_vec();
    let playlists = urls(&read(&links[0]).2);
    for playlist in &playlists {
        links.push(urls(&read(playlist).2).remove(0));
    }
    links.push(read(&links[1]).1);
    links.push(locations(&read(&links[3]).2).remove(0));
    [links, playlists].concat()
}

fn signed(world: &Putemu, name: &str, token: &str) -> String {
    format!("{}{VIDEO_PATH}/{name}?oauth_token={token}", world.url)
}

fn answer(url: &str) -> u16 {
    read(url).0
}

#[test]
fn an_expired_link_answers_401_until_the_client_asks_for_a_new_token() {
    let putemu = Putemu::start(&[]);
    let other = putemu.world(&json!({}));
    let token = || {
        let info = putemu.read("/v2/account/info?download_token=1").1;
        info["info"]["download_token"].as_str().unwrap().to_owned()
    };
    let first = token();
    let mut known = vec![first.clone()];
    for _ in 0..2 {
        let old = links(&putemu, known.last().unwrap());
        assert!(old.iter().all(|url| answer(url) < 400), "{old:?}");
        assert_eq!(putemu.control("POST", "links/expire", &Value::Null).0, 200);
        for url in &old {
            assert_eq!(answer(url), 401, "{url}");
        }
        let new = token();
        assert!(!known.contains(&new), "{new}");
        let new_links = links(&putemu, &new);
        assert!(
            new_links.iter().all(|url| answer(url) < 400),
            "{new_links:?}"
        );
        known.push(new);
    }
    assert_eq!(answer(&putemu.video), 401);
    assert_eq!(answer(&other.video), 200);
    putemu.control("POST", "reset", &Value::Null);
    assert_eq!(token(), first);
    assert_eq!(answer(&putemu.video), 200);
}

#[test]
fn a_video_that_plays_goes_on_when_its_link_expires() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "bytes_per_second": 1_000_000 });
    putemu.fault(&json!({ "operation": "media.content", "effect": effect }));
    let mut video = putemu.open_video();
    let mut bytes = vec![0; VIDEO.len()];
    let (first, others) = bytes.split_at_mut(1000);
    video.read_exact(first).unwrap();
    putemu.control("POST", "links/expire", &Value::Null);
    assert_eq!(answer(&putemu.video), 401);
    video.read_exact(others).unwrap();
    assert!(bytes == VIDEO);
}

#[test]
fn hidden_subtitles_come_only_when_a_client_asks() {
    let putemu = Putemu::start(&[]);
    let subtitles = |option: &str| {
        let master = format!("{VIDEO_PATH}/hls/media.m3u8?oauth_token=putemu-token{option}");
        let (_, _, playlist) = read(&format!("{}{master}", putemu.url));
        playlist.matches("TYPE=SUBTITLES").count()
    };
    let options = [
        "",
        "&subtitle_key=all",
        "&max_subtitle_count=-1",
        "&max_subtitle_count=0",
    ];
    assert_eq!(options.map(subtitles), [1, 1, 1, 0]);
    let settings = json!({ "hide_subtitles": true });
    assert_eq!(putemu.post("/v2/account/settings", &settings).0, 200);
    assert_eq!(options.map(subtitles), [0, 0, 1, 0]);
}
