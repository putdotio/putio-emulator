use std::collections::BTreeMap;
use std::io::Write;
use std::net::TcpStream;

use crate::common::{Putemu, rest, wait_for};
use serde_json::{Value, json};

const MB: usize = 1024 * 1024;
/// `Tide.bin`
const NAME: &str = "VGlkZS5iaW4=";
/// `Tide.torrent`
const TORRENT: &str = "VGlkZS50b3JyZW50";
/// 101
const FILMS: &str = "MTAx";

struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }
}

fn send(putemu: &Putemu, method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Answer {
    let mut request = ureq::http::Request::builder()
        .method(method)
        .uri(url)
        .header("authorization", format!("token {}", putemu.token))
        .header("origin", "http://localhost:3000")
        .header("tus-resumable", "1.0.0");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent();
    let reply = if body.is_empty() {
        agent.run(request.body(()).unwrap()).unwrap()
    } else {
        agent.run(request.body(body).unwrap()).unwrap()
    };
    let headers = reply.headers().iter();
    Answer {
        status: reply.status().as_u16(),
        headers: headers
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
            .collect(),
    }
}

fn create(putemu: &Putemu, name: &str, parent: &str, length: usize) -> Answer {
    let length = length.to_string();
    let metadata = format!("callback_url ,name {name},parent_id {parent},type ");
    let headers = [
        ("upload-length", length.as_str()),
        ("upload-metadata", &metadata),
    ];
    send(
        putemu,
        "POST",
        &format!("{}/files/", putemu.url),
        &headers,
        b"",
    )
}

fn begin(putemu: &Putemu, length: usize) -> String {
    let created = create(putemu, NAME, FILMS, length);
    assert_eq!(created.status, 201);
    created.header("location").to_owned()
}

fn patch(putemu: &Putemu, upload: &str, offset: usize, bytes: &[u8]) -> Answer {
    let offset = offset.to_string();
    let headers = [
        ("upload-offset", offset.as_str()),
        ("content-type", "application/offset+octet-stream"),
    ];
    send(putemu, "PATCH", upload, &headers, bytes)
}

/// Starts a `PATCH` from the first byte and sends only some of it.
fn patch_some(putemu: &Putemu, upload: &str, content: &[u8], sent: usize) -> TcpStream {
    let path = upload.strip_prefix(&putemu.url).unwrap();
    let mut stream = putemu.open(&format!(
        "PATCH {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Authorization: token {}\r\nUpload-Offset: 0\r\nContent-Length: {}\r\n\
         Content-Type: application/offset+octet-stream\r\n\r\n",
        putemu.token,
        content.len()
    ));
    let _ = stream.write_all(&content[..sent]);
    stream
}

fn offset(putemu: &Putemu, upload: &str) -> usize {
    let head = send(putemu, "HEAD", upload, &[], b"");
    assert_eq!(head.status, 200);
    head.header("upload-offset").parse().unwrap()
}

fn has_content(putemu: &Putemu, id: &str, content: &[u8]) -> bool {
    let file = putemu.read(&format!("/v2/files/{id}")).1["file"].clone();
    assert_eq!(
        (&file["name"], &file["parent_id"]),
        (&json!("Tide.bin"), &json!(101))
    );
    putemu.download(&file["id"]) == content
}

/// Uploads a torrent file and returns the ID of its transfer.
fn add_torrent(putemu: &Putemu, bytes: &[u8]) -> String {
    let created = create(putemu, TORRENT, FILMS, bytes.len());
    assert_eq!(created.status, 201);
    let done = patch(putemu, created.header("location"), 0, bytes);
    assert_eq!(done.status, 204);
    assert_eq!(done.header("putio-file-id"), "");
    done.header("putio-transfer-id").to_owned()
}

/// Checks how many bytes the world keeps. An upload that only names its length takes no room.
#[track_caller]
fn assert_stored(putemu: &Putemu, bytes: usize) {
    let room = 64 * MB - bytes;
    let answers = [room, room + 1].map(|length| create(putemu, NAME, FILMS, length).status);
    assert_eq!(answers, [201, 413], "not {bytes} bytes");
}

fn content() -> Vec<u8> {
    (0..5 * MB + 3).map(|place| (place * 7 / 5) as u8).collect()
}

#[test]
fn an_upload_goes_on_after_a_fault_stopped_it() {
    let putemu = Putemu::start(&[]);
    let content = content();
    let upload = begin(&putemu, content.len());
    let effect = json!({ "stop_upload_after": 2 * MB });
    putemu.fault(&json!({ "operation": "uploads.append", "effect": effect, "times": 1 }));
    let stopped = patch_some(&putemu, &upload, &content, content.len());
    assert_eq!(rest(stopped), b"");
    assert_eq!(offset(&putemu, &upload), 2 * MB);

    let done = patch(&putemu, &upload, 2 * MB, &content[2 * MB..]);
    let length = content.len().to_string();
    assert_eq!((done.status, done.header("upload-offset")), (204, &*length));
    let id = done.header("putio-file-id").to_owned();
    assert!(has_content(&putemu, &id, &content));

    let head = send(&putemu, "HEAD", &upload, &[], b"");
    assert_eq!(head.header("upload-length"), length);
    assert_eq!(head.header("putio-file-id"), id);
    assert_eq!(patch(&putemu, &upload, content.len(), b"x").status, 413);
}

#[test]
fn a_lost_final_reply_leaves_one_complete_file_before_the_offset_check() {
    let putemu = Putemu::start(&[]);
    let content = b"abc\0\xffde";
    let upload = begin(&putemu, content.len());
    let before = putemu.names(101);
    putemu.fault(&json!({ "operation": "uploads.append", "effect": "lose_reply", "times": 1 }));
    let sent = patch_some(&putemu, &upload, content, content.len());
    assert_eq!(rest(sent), b"");

    let listed = putemu.read("/v2/files/list?parent_id=101").1;
    let files = listed["files"].as_array().unwrap();
    assert_eq!(files.len(), before.len() + 1);
    let file = files.iter().find(|f| f["name"] == "Tide.bin").unwrap();
    assert_eq!(file["size"], content.len());
    let id = file["id"].to_string();

    let head = send(&putemu, "HEAD", &upload, &[], b"");
    assert_eq!(head.status, 200);
    assert_eq!(head.header("upload-offset"), content.len().to_string());
    assert_eq!(head.header("putio-file-id"), id);
    assert_eq!(patch(&putemu, &upload, 0, content).status, 409);
    let done = patch(&putemu, &upload, content.len(), b"");
    assert_eq!(done.status, 204);
    assert_eq!(done.header("putio-file-id"), id);
    assert_eq!(putemu.names(101).len(), before.len() + 1);
    assert!(has_content(&putemu, &id, content));
}

#[test]
fn only_the_last_connection_can_add_bytes() {
    let putemu = Putemu::start(&[]);
    let content = content();
    let upload = begin(&putemu, content.len());
    // The question can overtake the first bytes.
    let (mut old, mut place) = wait_for(|| {
        let old = patch_some(&putemu, &upload, &content, MB);
        let place = offset(&putemu, &upload);
        (place > 0).then_some((old, place))
    });
    assert!(place <= MB);
    let wrong = patch(&putemu, &upload, place + 1, b"x");
    assert_eq!(wrong.status, 409);
    let _ = old.write_all(&content[MB..]);
    let reply = String::from_utf8(rest(old)).unwrap();
    assert!(reply.starts_with("HTTP/1.1 409"), "{reply}");
    assert_eq!(offset(&putemu, &upload), place);

    while place < content.len() {
        let end = content.len().min(place + 2 * MB);
        let sent = patch(&putemu, &upload, place, &content[place..end]);
        assert_eq!(sent.status, 204);
        place = sent.header("upload-offset").parse().unwrap();
        assert_eq!(
            (place, sent.header("putio-file-id").is_empty()),
            (end, end < content.len())
        );
    }
    let head = send(&putemu, "HEAD", &upload, &[], b"");
    assert!(has_content(&putemu, head.header("putio-file-id"), &content));
}

#[test]
fn refuses_what_does_not_fit() {
    let putemu = Putemu::start(&[]);
    let upload = begin(&putemu, 3);
    assert_eq!(patch(&putemu, &upload, 1, b"xx").status, 409);
    assert_eq!(patch(&putemu, &upload, 0, b"long").status, 413);
    assert_eq!(offset(&putemu, &upload), 0);
    let headers = [("upload-offset", "0"), ("content-type", "text/plain")];
    assert_eq!(
        send(&putemu, "PATCH", &upload, &headers, b"abc").status,
        501
    );
    let wrong = format!("{}/files/99", putemu.url);
    assert_eq!(patch(&putemu, &wrong, 0, b"x").status, 404);
    assert_eq!(send(&putemu, "HEAD", &wrong, &[], b"").status, 404);
    // A video and a folder that does not exist.
    assert_eq!(create(&putemu, NAME, "MTAwMQ==", 1).status, 400);
    assert_eq!(create(&putemu, NAME, "OTk5", 1).status, 404);
    putemu.control("POST", "reset", &Value::Null);
    assert_eq!(send(&putemu, "HEAD", &upload, &[], b"").status, 404);
}

#[test]
fn an_empty_file_needs_no_bytes() {
    let putemu = Putemu::start(&[]);
    let created = create(&putemu, NAME, FILMS, 0);
    assert!(has_content(&putemu, created.header("putio-file-id"), b""));
    let exposed = created.header("access-control-expose-headers");
    for name in [
        "Location",
        "Putio-File-Id",
        "Upload-Offset",
        "Upload-Length",
    ] {
        assert!(exposed.contains(name), "{exposed}");
    }
}

#[test]
fn a_torrent_file_starts_a_transfer() {
    let parent = Putemu::start(&[]);
    let putemu = parent.world(&json!({}));
    putemu.at("10:00:00");
    let original = b"d\0\xff\r\ne";
    let id = add_torrent(&putemu, original);
    let transfer = putemu.read(&format!("/v2/transfers/{id}"));
    let transfer = &transfer.1["transfer"];
    assert_eq!(
        json!([
            transfer["name"],
            transfer["type"],
            transfer["save_parent_id"]
        ]),
        json!(["Tide.torrent", "TORRENT", 101])
    );
    putemu.at("10:00:14");
    let event = putemu.latest_event();
    assert_eq!(event["transfer_name"], "Tide.torrent");
    assert_eq!(putemu.download_torrent(&event), original);
}

#[test]
fn torrent_bytes_count_once_until_the_event_is_removed() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    assert_stored(&putemu, 0);
    let first = add_torrent(&putemu, b"abc");
    putemu.at("10:00:01");
    let second = add_torrent(&putemu, b"\0\xffcde");
    assert_stored(&putemu, 8);

    // Only the first transfer has finished.
    putemu.at("10:00:14");
    assert_stored(&putemu, 8);
    putemu.at("10:00:15");
    assert_stored(&putemu, 8);
    for (action, id) in [("clean", first), ("cancel", second)] {
        let ids = json!({ "transfer_ids": id });
        let path = format!("/v2/transfers/{action}");
        assert_eq!(putemu.post(&path, &ids).0, 200);
        assert_eq!(putemu.read(&format!("/v2/transfers/{id}")).0, 404);
        assert_stored(&putemu, 8);
    }
    let newest = putemu.latest_event();
    let page = format!("/v2/events/list?per_page=1&before={}", newest["id"]);
    let older = &putemu.read(&page).1["events"][0];
    assert_eq!(putemu.download_torrent(&newest), b"\0\xffcde");
    assert_eq!(putemu.download_torrent(older), b"abc");

    let delete = format!("/v2/events/delete/{}", older["id"]);
    assert_eq!(putemu.post(&delete, &json!({})).0, 200);
    assert_stored(&putemu, 5);
    assert_eq!(putemu.download_torrent(&newest), b"\0\xffcde");
    assert_eq!(putemu.post("/v2/events/delete", &json!({})).0, 200);
    assert_stored(&putemu, 0);
}

#[test]
fn removing_an_active_transfer_frees_its_torrent_bytes() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let cancel = json!({ "transfer_ids": add_torrent(&putemu, b"abc") });
    assert_stored(&putemu, 3);
    assert_eq!(putemu.post("/v2/transfers/cancel", &cancel).0, 200);
    assert_stored(&putemu, 0);

    add_torrent(&putemu, b"abc");
    assert_stored(&putemu, 3);
    let clear = json!({ "active_transfers": true });
    assert_eq!(putemu.post("/v2/account/clear", &clear).0, 200);
    assert_stored(&putemu, 0);

    add_torrent(&putemu, b"abc");
    assert_stored(&putemu, 3);
    let file = begin(&putemu, 2);
    assert_eq!(patch(&putemu, &file, 0, b"xy").status, 204);
    assert_stored(&putemu, 5);
    assert_eq!(putemu.control("POST", "reset", &Value::Null).0, 200);
    assert_stored(&putemu, 0);
}

#[test]
fn history_keeps_the_torrent_only_if_enabled_at_completion() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let history = |enabled: bool| {
        let body = json!({ "history_enabled": enabled });
        assert_eq!(putemu.post("/v2/account/settings", &body).0, 200);
    };
    let id = add_torrent(&putemu, b"abc");
    history(false);
    assert_stored(&putemu, 3);
    putemu.at("10:00:14");
    let transfer = putemu.read(&format!("/v2/transfers/{id}")).1;
    assert_eq!(transfer["transfer"]["status"], "COMPLETED");
    assert_eq!(putemu.read("/v2/events/list").1["events"], json!([]));
    assert_stored(&putemu, 0);

    add_torrent(&putemu, b"abc");
    assert_stored(&putemu, 3);
    history(true);
    putemu.at("10:00:28");
    assert_stored(&putemu, 3);
    assert_eq!(putemu.download_torrent(&putemu.latest_event()), b"abc");
    history(false);
    assert_stored(&putemu, 0);

    history(true);
    add_torrent(&putemu, b"abc");
    putemu.at("10:00:42");
    assert_stored(&putemu, 3);
    let clear = json!({ "history": true });
    assert_eq!(putemu.post("/v2/account/clear", &clear).0, 200);
    assert_stored(&putemu, 0);

    add_torrent(&putemu, b"abc");
    putemu.at("10:00:56");
    assert_stored(&putemu, 3);
    assert_eq!(putemu.control("POST", "reset", &Value::Null).0, 200);
    assert_stored(&putemu, 0);
}

#[test]
fn a_wrong_offset_does_not_disturb_an_upload() {
    let putemu = Putemu::start(&[]);
    let content = content();
    let upload = begin(&putemu, content.len());
    putemu.fault(&json!({ "operation": "uploads.append", "effect": "hold", "times": 1 }));
    // Nobody reads while the fault holds, so this has to fit into the buffers of the system.
    let some = 16 * 1024;
    let mut first = patch_some(&putemu, &upload, &content, some);
    putemu.wait_for_fault("waiting", 1);
    putemu.control(
        "POST",
        "fault/release",
        &json!({ "operation": "uploads.append" }),
    );
    for _ in 0..20 {
        assert_eq!(patch(&putemu, &upload, content.len(), b"x").status, 409);
    }
    first.write_all(&content[some..]).unwrap();
    let reply = String::from_utf8(rest(first)).unwrap();
    assert!(reply.starts_with("HTTP/1.1 204"), "{reply}");
}

/// Sends all bytes from the start of an upload, but not the end of the request.
fn patch_without_end(putemu: &Putemu, upload: &str, bytes: &str) -> TcpStream {
    let path = upload.strip_prefix(&putemu.url).unwrap();
    putemu.open(&format!(
        "PATCH {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n\
         Authorization: token {}\r\nUpload-Offset: 0\r\nConnection: close\r\n\
         Content-Type: application/offset+octet-stream\r\n\r\n{:x}\r\n{bytes}\r\n",
        putemu.token,
        bytes.len()
    ))
}

#[test]
fn an_upload_without_an_end_still_becomes_a_file() {
    let putemu = Putemu::start(&[]);
    let upload = begin(&putemu, 3);
    let head = wait_for(|| {
        let _stream = patch_without_end(&putemu, &upload, "abc");
        let head = send(&putemu, "HEAD", &upload, &[], b"");
        (head.header("upload-offset") == "3").then_some(head)
    });
    assert!(has_content(&putemu, head.header("putio-file-id"), b"abc"));
}

#[test]
fn a_request_never_gets_the_result_of_the_one_that_replaced_it() {
    let putemu = Putemu::start(&[]);
    let upload = begin(&putemu, 5);
    let mut old = patch_without_end(&putemu, &upload, "abc");
    // The offset is wrong until the first bytes are there.
    let new = wait_for(|| {
        let new = patch(&putemu, &upload, 3, b"de");
        (new.status != 409).then_some(new)
    });
    assert_eq!((new.status, new.header("upload-offset")), (204, "5"));
    old.write_all(b"0\r\n\r\n").unwrap();
    let reply = String::from_utf8(rest(old)).unwrap();
    assert!(reply.starts_with("HTTP/1.1 409"), "{reply}");
    assert!(!reply.contains("putio-file-id"), "{reply}");
    assert!(has_content(&putemu, new.header("putio-file-id"), b"abcde"));
}

#[test]
fn an_old_address_never_leads_to_a_new_upload() {
    let putemu = Putemu::start(&[]);
    let other = Putemu::start(&[]);
    let old = begin(&putemu, 3);
    assert_eq!(patch(&putemu, &old, 0, b"a").status, 204);
    putemu.control("POST", "reset", &Value::Null);
    for world in [&putemu, &other] {
        let new = begin(world, 3);
        let old = old.replace(&putemu.url, &world.url);
        assert_eq!(send(world, "HEAD", &old, &[], b"").status, 404);
        for place in [0, 1] {
            assert_eq!(patch(world, &old, place, b"b").status, 404);
        }
        assert_eq!(offset(world, &new), 0);
    }
}

#[test]
fn an_upload_that_does_not_fit_blocks_no_other() {
    let putemu = Putemu::start(&[]);
    assert_eq!(create(&putemu, NAME, FILMS, 64 * MB + 1).status, 413);
    let content = vec![7; 40 * MB];
    let uploads = [0, 1].map(|_| begin(&putemu, content.len()));
    for (upload, status) in uploads.iter().zip([204, 413]) {
        assert_eq!(patch(&putemu, upload, 0, &content).status, status);
    }
    assert_eq!(create(&putemu, NAME, FILMS, 40 * MB).status, 413);
    assert_eq!(send(&putemu, "HEAD", &uploads[1], &[], b"").status, 404);
    let small = begin(&putemu, 20 * MB);
    let sent = patch(&putemu, &small, 0, &content[..20 * MB]);
    assert_eq!(sent.status, 204);
}

#[test]
fn a_short_part_does_not_use_up_the_fault() {
    let putemu = Putemu::start(&[]);
    let upload = begin(&putemu, 10);
    let effect = json!({ "stop_upload_after": 4 });
    putemu.fault(&json!({ "operation": "uploads.append", "effect": effect, "times": 1 }));
    let mut short = patch_without_end(&putemu, &upload, "ab");
    short.write_all(b"0\r\n\r\n").unwrap();
    assert!(rest(short).starts_with(b"HTTP/1.1 204"));
    let state = || putemu.control("GET", "fault", &Value::Null).1["faults"].clone();
    assert_eq!(
        (&state()[0]["times"], &state()[0]["acted"]),
        (&json!(1), &json!(0))
    );

    let path = upload.strip_prefix(&putemu.url).unwrap();
    let long = rest(putemu.open(&format!(
        "PATCH {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nTransfer-Encoding: chunked\r\n\
         Authorization: token {}\r\nUpload-Offset: 2\r\nConnection: close\r\n\
         Content-Type: application/offset+octet-stream\r\n\r\n8\r\ncccccccc\r\n0\r\n\r\n",
        putemu.token
    )));
    assert_eq!(long, b"");
    assert_eq!(offset(&putemu, &upload), 6);
    let log = putemu.log(&[]);
    let named: Vec<_> = log
        .iter()
        .filter(|entry| !entry["fault"].is_null())
        .collect();
    assert_eq!(named.len(), 1);
    assert_eq!(
        (&named[0]["fault"], &named[0]["status"]),
        (&effect, &Value::Null)
    );
}

#[test]
fn one_request_uses_one_fault() {
    let putemu = Putemu::start(&[]);
    let fault =
        |effect: Value| json!({ "operation": "uploads.append", "effect": effect, "times": 1 });
    let faults = [
        fault(json!({ "delay_ms": 1 })),
        fault(json!({ "stop_upload_after": 1 })),
    ];
    let world = putemu.world(&json!({ "situation": { "faults": faults } }));
    let upload = begin(&world, 4);
    assert_eq!(patch(&world, &upload, 0, b"ab").status, 204);
    let left = world.control("GET", "fault", &Value::Null).1["faults"].clone();
    assert_eq!(
        (&left[0]["acted"], &left[1]["acted"]),
        (&json!(1), &json!(0))
    );
}
