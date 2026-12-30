use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread::sleep;
use std::time::Duration;

use crate::common::{Putemu, STEADY, VIDEO, rest, wait_for};
use serde_json::{Value, json};

const MB: usize = 1024 * 1024;
const FILMS: u64 = 101;

/// The form that the CLI sends: the file comes first.
fn form(name: &str, parent: u64, content: &[u8]) -> Vec<u8> {
    let part = "--x\r\ncontent-disposition: form-data; name=";
    let mut body = format!("{part}\"file\"; filename=\"blob\"\r\n\r\n").into_bytes();
    body.extend(content);
    body.extend(
        format!(
            "\r\n{part}\"filename\"\r\n\r\n{name}\r\n{part}\"parent_id\"\r\n\r\n{parent}\r\n--x--\r\n"
        )
        .bytes(),
    );
    body
}

fn begin(putemu: &Putemu, token: &str, length: usize) -> TcpStream {
    putemu.open(&format!(
        "POST /v2/files/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {length}\r\n\
         Content-Type: multipart/form-data; boundary=x\r\n\r\n"
    ))
}

fn reply(mut stream: TcpStream) -> (u16, Value) {
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap())
}

fn upload(putemu: &Putemu, name: &str, content: &[u8]) -> (u16, Value) {
    let body = form(name, FILMS, content);
    let mut stream = begin(putemu, &putemu.token, body.len());
    stream.write_all(&body).unwrap();
    reply(stream)
}

/// Waits for the entry of a request that got no reply.
fn wait_for_left(putemu: &Putemu, operation: &str) -> Value {
    let entry = wait_for(|| {
        let log = putemu.control("GET", "log", &Value::Null).1;
        let mut requests = log["requests"].as_array().unwrap().iter();
        requests.find(|entry| entry["status"].is_null()).cloned()
    });
    assert_eq!(entry["operation"], operation);
    entry
}

fn bytes(length: usize) -> Vec<u8> {
    (0..length).map(|place| (place * 7 / 5) as u8).collect()
}

#[test]
fn a_guest_can_choose_the_original_upload_or_its_mp4_copy() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let original = b"uploaded video";
    let id = &upload(&putemu, "Tide.mkv", original).1["file"]["id"];
    let (status, share) = putemu.post(&format!("/v2/public_share/{id}"), &json!({}));
    assert_eq!(status, 200);
    let token = share["public_share"]["token"].as_str().unwrap();
    let mp4 = format!("/v2/files/{id}/mp4");
    assert_eq!(putemu.post(&mp4, &json!({})).0, 200);
    putemu.at("10:00:12");
    let path = format!(
        "/v2/public_share/files/list?oauth_token={token}&stream_url_parent=1&mp4_status_parent=1"
    );
    let parent = &putemu.get(&path).1["parent"];
    let read = |key: &str| ureq::get(parent[key].as_str().unwrap()).call().unwrap();
    assert!(read("stream_url").body_mut().read_to_vec().unwrap() == original);
    let mut copy = read("mp4_stream_url");
    assert_eq!(copy.headers()["content-type"], "video/mp4");
    assert!(copy.body_mut().read_to_vec().unwrap() == VIDEO);
}

#[test]
fn same_named_torrents_keep_their_own_bytes_in_history() {
    let putemu = Putemu::start(&[]);
    // The first upload gets event 2. File 2 has lost its content.
    let world = putemu.world(&json!({ "situation": {
        "files": [
            { "id": FILMS, "name": "Films", "files": [] },
            { "id": 2, "name": "Lost.mp4" }
        ],
        "lost_files": [2]
    }}));
    world.at("10:00:00");
    let uploads = [b"abc\0\xff", b"abc\0\xfe"];
    let transfers = uploads.map(|bytes| {
        let (status, sent) = upload(&world, "Tide.torrent", bytes);
        assert_eq!(status, 200);
        sent["transfer"]["id"].clone()
    });
    let link = "https://example.com/Tide.torrent";
    assert_eq!(
        world.post("/v2/transfers/add", &json!({ "url": link })).0,
        200
    );
    world.at("10:00:14");
    let files = transfers.map(|id| {
        let done = world.read(&format!("/v2/transfers/{id}")).1;
        done["transfer"]["file_id"].clone()
    });
    assert_ne!(files[0], files[1]);
    assert_eq!(world.post("/v2/transfers/clean", &json!({})).0, 200);
    let remove = json!({ "file_ids": files[0].to_string() });
    assert_eq!(world.post("/v2/files/delete?skip_trash=1", &remove).0, 200);
    assert_eq!(world.read(&format!("/v2/files/{}", files[0])).0, 404);
    let history = world.read("/v2/events/list").1;
    let events = history["events"].as_array().unwrap();
    assert_eq!(events.len(), 4);
    assert_eq!(events[0]["source"], link);
    for (file, bytes) in files.iter().zip(uploads) {
        let event = events.iter().find(|e| e["file_id"] == *file).unwrap();
        let id = &event["id"];
        let path = format!("/v2/events/{id}/torrent");
        let mut reply = STEADY
            .get(format!("{}{path}", world.url))
            .header("authorization", format!("Bearer {}", world.token))
            .call()
            .unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.headers()["content-type"], "application/x-bittorrent");
        assert_eq!(
            reply.headers()["content-disposition"],
            "inline; filename=\"Tide.torrent\""
        );
        assert_eq!(reply.body_mut().read_to_vec().unwrap(), bytes);
        let delete = format!("/v2/events/delete/{id}");
        assert_eq!(world.post(&delete, &json!({})).0, 200);
        let (status, error) = world.read(&path);
        assert_eq!((status, &error["error_type"]), (404, &json!("NotFound")));
    }
    for event in [&events[0], &events[3]] {
        let path = format!("/v2/events/{}/torrent", event["id"]);
        let (status, error) = world.read(&path);
        assert_eq!((status, &error["error_type"]), (404, &json!("NotFound")));
    }
}

#[test]
fn an_expired_torrent_link_can_be_replaced_from_history() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let content = b"tide";
    assert_eq!(upload(&putemu, "Tide.TORRENT", content).0, 200);
    putemu.at("10:00:14");
    let event = putemu.latest_event();
    assert_eq!(event["transfer_name"], "Tide.TORRENT");
    let path = format!("/v2/events/{}/torrent", event["id"]);
    let share = putemu.post("/v2/public_share/101", &json!({})).1;
    let guest = share["public_share"]["token"].as_str().unwrap();
    let (status, error) = putemu.get(&format!("{path}?oauth_token={guest}"));
    assert_eq!(
        (status, &error["error_type"]),
        (401, &json!("invalid_scope"))
    );
    let source = event["source"].as_str().unwrap();
    let old = source.strip_prefix(&putemu.url).unwrap();
    assert_eq!(putemu.get(old).0, 200);
    assert_eq!(putemu.control("POST", "links/expire", &Value::Null).0, 200);
    for link in [&*path, old] {
        let (status, error) = putemu.get(link);
        assert_eq!(
            (status, &error["error_type"]),
            (401, &json!("Unauthorized"))
        );
    }
    let fresh = putemu.latest_event();
    assert_eq!(fresh["id"], event["id"]);
    assert_eq!(putemu.download_torrent(&fresh), content);
    for token in [&putemu.token, &putemu.download_token()] {
        let auth = format!("Bearer {token}");
        let headers = [("authorization", auth.as_str())];
        assert_eq!(putemu.send("GET", &path, &headers, "").0, 200);
    }
    assert!(putemu.log(&["--unknown"]).is_empty());
}

#[test]
fn a_large_file_comes_back_unchanged() {
    let putemu = Putemu::start(&[]);
    let content = bytes(5 * MB + 3);
    let (status, sent) = upload(&putemu, "Tide.bin", &content);
    assert_eq!(status, 200, "{sent}");
    let file = &sent["file"];
    assert_eq!(
        json!([
            file["name"],
            file["parent_id"],
            file["size"],
            file["file_type"]
        ]),
        json!(["Tide.bin", FILMS, content.len(), "FILE"])
    );
    assert_eq!(file["crc32"], format!("{:08x}", crc32fast::hash(&content)));
    assert!(putemu.download(&file["id"]) == content);
    let entry = &putemu.log(&[])[0];
    assert_eq!(entry["operation"], "files.upload");
    assert_eq!(
        (&entry["status"], &entry["unknown"]),
        (&json!(200), &json!(false))
    );
}

#[test]
fn only_the_sample_video_has_a_stream() {
    let putemu = Putemu::start(&[]);
    for (content, status) in [(VIDEO, 200), (&*bytes(1000), 501)] {
        let id = upload(&putemu, "New.mp4", content).1["file"]["id"].clone();
        assert!(putemu.download(&id) == content);
        let path = format!("/v2/files/{id}/hls/media.m3u8");
        assert_eq!(putemu.read(&path).0, status);
        let path = format!("/v2/files/{id}?video_metadata=1");
        let metadata = &putemu.read(&path).1["file"]["video_metadata"];
        assert_eq!(metadata.is_null(), status == 501);
    }
}

#[test]
fn an_upload_that_the_client_leaves_keeps_nothing() {
    let putemu = Putemu::start(&[]);
    let before = putemu.names(FILMS);
    // Two of them together would be too large.
    for _ in 0..2 {
        putemu.control("POST", "reset", &Value::Null);
        let body = form("Left.bin", FILMS, &bytes(40 * MB));
        let mut stream = begin(&putemu, &putemu.token, body.len());
        stream.write_all(&body[..39 * MB]).unwrap();
        drop(stream);
        wait_for_left(&putemu, "files.upload");
        assert_eq!(putemu.names(FILMS), before);
        let (status, sent) = upload(&putemu, "Kept.bin", &body[..40 * MB]);
        assert_eq!(status, 200, "{sent}");
    }
}

#[test]
fn a_request_that_waits_gets_an_entry_when_its_client_leaves() {
    let putemu = Putemu::start(&[]);
    putemu.fault(&json!({ "operation": "files.next", "effect": "hold" }));
    let path = format!("/v2/files/1003/next-file?oauth_token={}", putemu.token);
    let held = putemu.open(&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"));
    putemu.wait_for_fault("waiting", 1);
    drop(held);
    let entry = wait_for_left(&putemu, "files.next");
    assert_eq!(
        (&entry["file"], &entry["unknown"]),
        (&json!(1003), &json!(false))
    );
    let output = putemu.run(&["log"]);
    assert!(output.status.success());
}

#[test]
fn uploads_have_a_limit_until_a_file_or_the_world_goes() {
    let putemu = Putemu::start(&[]);
    let content = bytes(40 * MB);
    let id = upload(&putemu, "One.bin", &content).1["file"]["id"].clone();
    let is_full = || {
        let (status, error) = upload(&putemu, "More.bin", &content);
        assert_eq!(
            (status, &error["error_type"]),
            (413, &json!("PUTEMU_TOO_LARGE"))
        );
        assert!(!putemu.names(FILMS).contains(&"More.bin".to_owned()));
    };
    is_full();
    let ids = json!({ "file_ids": id.to_string() });
    assert_eq!(putemu.post("/v2/files/delete", &ids).0, 200);
    is_full();
    assert_eq!(putemu.post("/v2/trash/delete", &ids).0, 200);
    assert_eq!(upload(&putemu, "Two.bin", &content).0, 200);
    is_full();
    putemu.control("POST", "reset", &Value::Null);
    assert_eq!(upload(&putemu, "Two.bin", &content).0, 200);
}

#[test]
fn a_reset_ends_an_upload_on_its_way() {
    let putemu = Putemu::start(&[]);
    let new = putemu.view();
    let body = form("Late.bin", FILMS, &bytes(2 * MB));
    let mut stream = begin(&putemu, &putemu.token, body.len());
    stream.write_all(&body[..MB]).unwrap();
    putemu.control("POST", "reset", &Value::Null);
    let _ = stream.write_all(&body[MB..]);
    let reply = String::from_utf8(rest(stream)).unwrap();
    assert!(
        reply.is_empty() || reply.contains("PUTEMU_RESET"),
        "{reply}"
    );
    assert_eq!(putemu.view(), new);
}

#[test]
fn a_fault_stops_an_upload_after_some_bytes() {
    let putemu = Putemu::start(&[]);
    let stop = |place: usize| {
        let effect = json!({ "stop_upload_after": place });
        putemu.fault(&json!({ "operation": "files.upload", "effect": effect, "times": 1 }));
    };
    let content = bytes(3 * MB);
    let whole = form("Cut.bin", FILMS, &content).len();
    for place in [0, 1000, 2 * MB, whole - 1] {
        stop(place);
        let body = form("Cut.bin", FILMS, &content);
        let mut stream = begin(&putemu, &putemu.token, body.len());
        // The end of the form comes first, and the end of the request later.
        let _ = stream.write_all(&body[..whole - 2]);
        sleep(Duration::from_millis(50));
        let _ = stream.write_all(&body[whole - 2..]);
        assert_eq!(rest(stream), b"", "{place}");
        wait_for_left(&putemu, "files.upload");
        assert!(!putemu.names(FILMS).contains(&"Cut.bin".to_owned()));
    }
    stop(4 * MB);
    assert_eq!(upload(&putemu, "Cut.bin", &content).0, 200);
    let fault = putemu.control("GET", "fault", &Value::Null).1["faults"][0].clone();
    assert_eq!((&fault["times"], &fault["acted"]), (&json!(1), &json!(0)));

    let effect = json!({ "stop_upload_after": 1 });
    let wrong = json!({ "operation": "files.list", "effect": effect });
    assert_eq!(putemu.control("POST", "fault", &wrong).0, 400);
}

#[test]
fn a_form_that_never_begins_has_a_limit() {
    let putemu = Putemu::start(&[]);
    let body = vec![0; 70 * MB];
    let mut stream = begin(&putemu, &putemu.token, body.len());
    stream.write_all(&body).unwrap();
    let (status, error) = reply(stream);
    assert_eq!(
        (status, &error["error_type"]),
        (413, &json!("PUTEMU_TOO_LARGE"))
    );
}

#[test]
fn a_refused_upload_hears_why() {
    let putemu = Putemu::start(&["--record"]);
    let content = bytes(8 * MB);
    let body = form("No.bin", FILMS, &content);
    let mut stream = begin(&putemu, "nope", body.len());
    stream.write_all(&body).unwrap();
    assert_eq!(reply(stream).0, 401);

    let fault = json!({ "operation": "files.upload", "effect": { "status": 503 }, "times": 1 });
    putemu.fault(&fault);
    assert_eq!(upload(&putemu, "No.bin", &content).0, 503);

    let body = form("No.bin", 1001, b"x");
    let mut stream = begin(&putemu, &putemu.token, body.len());
    stream.write_all(&body).unwrap();
    assert_eq!(reply(stream).1["error_type"], "NotFolder");
    assert!(!putemu.names(FILMS).contains(&"No.bin".to_owned()));

    let records = putemu.control("GET", "records", &Value::Null).1;
    for record in records["requests"].as_array().unwrap() {
        if record["path"] == "/v2/files/upload" {
            let reason = record["body_missing"].as_str().unwrap();
            assert!(reason.contains("no copy of an upload"), "{record}");
        }
    }
}

#[test]
fn a_new_name_does_not_change_the_type() {
    let putemu = Putemu::start(&[]);
    let rename = |id: &Value, name: &str| {
        let body = json!({ "file_id": id, "name": name });
        assert_eq!(putemu.post("/v2/files/rename", &body).0, 200);
    };
    rename(&json!(1001), "Northbound.txt");
    let video = putemu.read("/v2/files/1001").1;
    assert_eq!(video["file"]["content_type"], "video/mp4");

    let video = upload(&putemu, "Notes.mp4", VIDEO).1["file"]["id"].clone();
    let notes = upload(&putemu, "Notes.bin", b"notes").1["file"]["id"].clone();
    rename(&notes, "Notes.srt");
    let path = format!("/v2/files/{video}/subtitles");
    assert_eq!(putemu.read(&path).1["subtitles"], json!([]));
}

#[test]
fn a_form_without_a_file_makes_none() {
    let putemu = Putemu::start(&[]);
    let before = putemu.names(FILMS);
    let body =
        "--x\r\ncontent-disposition: form-data; name=\"filename\"\r\n\r\nNo.bin\r\n--x--\r\n";
    let mut stream = begin(&putemu, &putemu.token, body.len());
    stream.write_all(body.as_bytes()).unwrap();
    assert_eq!(reply(stream).0, 400);
    assert_eq!(putemu.names(FILMS), before);
}
