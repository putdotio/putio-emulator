use std::io::{ErrorKind, Read};
use std::time::Duration;

use crate::common::{Putemu, STEADY, VIDEO, names};
use serde_json::{Value, json};

/// The status of a URL that may answer with an error.
fn status(url: &str) -> u16 {
    STEADY.get(url).call().unwrap().status().as_u16()
}

fn clock(putemu: &Putemu, time: &str) {
    let now = json!({ "now": time });
    assert_eq!(putemu.control("POST", "clock", &now).0, 200);
}

fn share(putemu: &Putemu, file: u64) -> Value {
    create(putemu, file).1["public_share"].clone()
}

fn link_token(share: &Value) -> &str {
    share["token"].as_str().unwrap()
}

fn create(putemu: &Putemu, file: u64) -> (u16, Value) {
    let path = format!("/v2/public_share/{file}?oauth_token={}", putemu.token);
    putemu.send("POST", &path, &[], "")
}

fn revoke(putemu: &Putemu, link: &Value) -> u16 {
    let path = format!(
        "/v2/public_share/{}?oauth_token={}",
        link["id"], putemu.token
    );
    putemu.send("DELETE", &path, &[], "").0
}

fn links(putemu: &Putemu) -> Vec<Value> {
    let (status, list) = putemu.read("/v2/public_share/list");
    assert_eq!(status, 200);
    list["public_shares"].as_array().unwrap().clone()
}

#[test]
fn a_link_stays_until_its_owner_revokes_it() {
    let putemu = Putemu::start(&[]);
    putemu.at("12:00:00");
    assert_eq!(links(&putemu), [] as [Value; 0]);
    let (status, video) = create(&putemu, 1001);
    let video = video["public_share"].clone();
    assert_eq!(status, 200);
    assert_eq!(
        video,
        json!({
            "created_at": "2030-01-01T12:00:00",
            "expiration_date": "2030-01-03T12:00:00",
            "id": 1,
            "owner": { "name": "robin" },
            "push_token": "putemu-link-push-1",
            "token": "putemu-link-1",
            "user_file": { "file_type": "VIDEO", "id": 1001, "name": "Northbound (2019).mp4" },
        })
    );
    let folder = create(&putemu, 101).1["public_share"].clone();
    assert_eq!(folder["user_file"]["file_type"], "FOLDER");
    assert_eq!(links(&putemu), [video.clone(), folder.clone()]);

    assert_eq!(
        (revoke(&putemu, &video), revoke(&putemu, &video)),
        (200, 404)
    );
    let again = create(&putemu, 1001).1["public_share"].clone();
    assert_ne!(again["token"], video["token"]);
    assert_eq!(links(&putemu), [folder, again]);
}

#[test]
fn an_app_finds_the_link_whose_reply_never_came() {
    let putemu = Putemu::start(&[]);
    putemu.fault(&json!({ "operation": "sharing.links.create", "effect": "hold_reply" }));
    let mut waiting = putemu.open(&format!(
        "POST /v2/public_share/1001 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\
         Authorization: Bearer {}\r\nConnection: close\r\n\r\n",
        putemu.token
    ));
    putemu.wait_for_fault("waiting", 1);
    waiting
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let error = waiting.read(&mut [0]).unwrap_err().kind();
    assert!([ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&error));
    drop(waiting);
    let found = links(&putemu);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["user_file"]["id"], 1001);
    assert_eq!(revoke(&putemu, &found[0]), 200);
    assert!(links(&putemu).is_empty());
}

#[test]
fn a_link_follows_its_file() {
    let putemu = Putemu::start(&[]);
    create(&putemu, 1001);
    let rename = json!({ "file_id": 1001, "name": "New.mp4" });
    assert_eq!(putemu.post("/v2/files/rename", &rename).0, 200);
    assert_eq!(links(&putemu)[0]["user_file"]["name"], "New.mp4");
    let delete = json!({ "file_ids": "1001" });
    assert_eq!(putemu.post("/v2/files/delete", &delete).0, 200);
    assert!(links(&putemu).is_empty());
}

#[test]
fn only_a_file_or_folder_of_the_account_gets_a_link() {
    let putemu = Putemu::start(&[]);
    let (status, root) = create(&putemu, 0);
    let error = root["error_type"].as_str();
    assert_eq!(
        (status, error),
        (400, Some("PUBLIC_SHARE_FOLDER_ROOT_NOT_ALLOWED"))
    );
    assert_eq!(create(&putemu, 999_999).0, 404);
    assert!(links(&putemu).is_empty());

    let world = putemu.world(&json!({}));
    let own = create(&world, 1001).1["public_share"]["token"].clone();
    assert_ne!(own, create(&putemu, 1001).1["public_share"]["token"]);
    assert_eq!(links(&putemu).len(), 1);
}

#[test]
fn a_fault_can_break_the_link_of_one_file() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "status": 503 });
    putemu.fault(&json!({ "operation": "sharing.links.create", "file": 1001, "effect": effect }));
    assert_eq!(
        (create(&putemu, 101).0, create(&putemu, 1001).0),
        (200, 503)
    );

    let fault = json!({ "operation": "sharing.links.revoke", "file": 1001, "effect": effect });
    assert_eq!(putemu.control("POST", "fault", &fault).0, 400);
}

#[test]
fn a_guest_sees_only_the_folder_that_the_link_opens() {
    let putemu = Putemu::start(&[]);
    putemu.at("12:00:00");
    let link = share(&putemu, 102);
    let token = link_token(&link);

    let (status, page) = putemu.get(&format!("/v2/public_share?id={token}"));
    assert_eq!(status, 200);
    assert_eq!(page["public_share"], link);
    for secret in ["putemu-token", "putemu-download-token"] {
        assert!(!page.to_string().contains(secret), "{secret}: {page}");
    }

    let (status, list) = putemu.get(&format!("/v2/public_share/files/list?oauth_token={token}"));
    assert_eq!(status, 200);
    assert_eq!(names(&list), ["Low Tide"]);
    assert_eq!(list["parent"]["id"], 102);
    assert_eq!(list["parent"]["parent_id"], Value::Null);

    let path =
        format!("/v2/public_share/files/list?parent_id=103&breadcrumbs=1&oauth_token={token}");
    let (status, list) = putemu.get(&path);
    assert_eq!(status, 200);
    let episodes = ["Low Tide – Episode 1.mp4", "Low Tide – Episode 2.mp4"];
    assert_eq!(names(&list), episodes);
    assert_eq!(list["breadcrumbs"], json!([[102, "Shows"]]));
    assert!(!list.to_string().contains("Your Files"), "{list}");

    let owner = putemu.read("/v2/files/list?parent_id=103").1;
    assert_eq!(list["files"], owner["files"]);

    let (status, url) = putemu.get(&format!(
        "/v2/public_share/files/1003/url?oauth_token={token}"
    ));
    assert_eq!(status, 200);
    let url = url["url"].as_str().unwrap();
    let mut reply = ureq::get(url).call().unwrap();
    assert!(reply.body_mut().read_to_vec().unwrap() == VIDEO);

    let folder = format!("/v2/public_share/files/102/url?oauth_token={token}");
    assert_eq!(putemu.get(&folder).0, 400, "a folder has no bytes");

    let file = format!("/v2/public_share/files/list?parent_id=1003&oauth_token={token}");
    let (status, list) = putemu.get(&file);
    assert_eq!(status, 200);
    assert_eq!(list["files"], json!([]));
    assert_eq!(list["parent"]["id"], 1003);

    for parent in [0, 101, 1001, 999_999] {
        let path = format!("/v2/public_share/files/list?parent_id={parent}&oauth_token={token}");
        assert_eq!(putemu.get(&path).0, 404, "{parent}");
    }
}

#[test]
fn a_guest_plays_the_file_that_the_link_opens() {
    let putemu = Putemu::start(&[]);
    putemu.at("12:00:00");
    let link = share(&putemu, 1001);
    let token = link_token(&link);
    let query = "parent_id=1001&breadcrumbs=1&codecs_parent=1&media_info_parent=1&\
                 mp4_status_parent=1&video_metadata_parent=1&stream_url_parent=1";
    let (status, list) = putemu.get(&format!(
        "/v2/public_share/files/list?{query}&oauth_token={token}"
    ));
    assert_eq!(status, 200);
    assert_eq!(list["files"], json!([]));
    assert_eq!(list["parent"]["id"], 1001);
    assert_eq!(list["parent"]["parent_id"], Value::Null);
    assert_eq!(list["breadcrumbs"], json!([]));
    assert_eq!(
        list["parent"]["content_type_and_codecs"],
        "video/mp4; codecs=\"avc1.64001F, mp4a.40.2\""
    );
    assert_eq!(list["parent"]["video_metadata"]["width"], 640);
    assert!(list["parent"]["media_info"]["streams"].is_array());
    assert_eq!(list["parent"]["need_convert"], false);
    assert_eq!(list["parent"]["mp4_size"], Value::Null);
    let stream = list["parent"]["stream_url"].as_str().unwrap();
    assert!(stream.starts_with(&putemu.url), "{stream}");
    let body = list.to_string();
    assert!(!body.contains("download-token"), "{body}");
    assert!(!body.contains("putemu-token"), "{body}");

    let (status, url) = putemu.get(&format!(
        "/v2/public_share/files/1001/url?oauth_token={token}"
    ));
    assert_eq!(status, 200);
    let url = url["url"].as_str().unwrap();
    assert_eq!(url, stream);
    let mut reply = ureq::get(url).call().unwrap();
    assert!(reply.body_mut().read_to_vec().unwrap() == VIDEO);

    for id in [101, 1003] {
        let path = format!("/v2/public_share/files/{id}/url?oauth_token={token}");
        assert_eq!(putemu.get(&path).0, 404, "{id} is not under the file");
    }
}

#[test]
fn a_record_identifies_the_guest_link() {
    let putemu = Putemu::start(&["--record"]);
    let link = share(&putemu, 101);
    let token = link_token(&link);
    putemu.get(&format!("/v2/public_share?id={token}"));
    putemu.get(&format!("/v2/public_share/files/list?oauth_token={token}"));
    let records = putemu.control("GET", "records", &Value::Null).1;
    assert_eq!(records["requests"][1]["query"]["id"], token);
    assert_eq!(records["requests"][2]["query"]["oauth_token"], token);
}

#[test]
fn a_guest_fault_can_target_one_file_in_a_folder() {
    let putemu = Putemu::start(&[]);
    let link = share(&putemu, 101);
    let url = |id| {
        format!(
            "/v2/public_share/files/{id}/url?oauth_token={}",
            link_token(&link)
        )
    };
    for operation in ["sharing.public.url", "sharing.public.stream"] {
        putemu.fault(&json!({"operation":operation,"file":1001,"effect":{"status":503},"times":1}));
    }
    let other = putemu.get(&url(1002)).1;
    assert_eq!(status(other["url"].as_str().unwrap()), 200);
    assert_eq!(putemu.get(&url(1001)).0, 503);
    let video = putemu.get(&url(1001)).1;
    let stream = video["url"].as_str().unwrap();
    assert_eq!(status(stream), 503);
    assert_eq!(status(stream), 200);
}

#[test]
fn a_guest_cannot_download_a_lost_file() {
    let putemu = Putemu::start(&["--situation", "lost-file"]);
    let link = share(&putemu, 1001);
    let token = link_token(&link);
    let path = format!("/v2/public_share/files/1001/url?oauth_token={token}");
    assert_eq!(putemu.get(&path).0, 410);
}

#[test]
fn expiry_and_revocation_end_guest_access_to_existing_urls() {
    let putemu = Putemu::start(&[]);
    putemu.at("12:00:00");
    let link = share(&putemu, 101);
    let token = link_token(&link).to_owned();
    let url = putemu
        .get(&format!(
            "/v2/public_share/files/1001/url?oauth_token={token}"
        ))
        .1["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let asks = || {
        [
            putemu.get(&format!("/v2/public_share?id={token}")).0,
            putemu
                .get(&format!("/v2/public_share/files/list?oauth_token={token}"))
                .0,
            putemu
                .get(&format!(
                    "/v2/public_share/files/1001/url?oauth_token={token}"
                ))
                .0,
            status(&url),
        ]
    };

    clock(&putemu, "2030-01-03T11:59:59Z");
    assert_eq!(asks(), [200, 200, 200, 200]);
    clock(&putemu, "2030-01-03T12:00:00Z");
    assert_eq!(asks(), [401, 401, 401, 401]);
    let listed = links(&putemu);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], link);
    assert_eq!(revoke(&putemu, &link), 200);

    let again = share(&putemu, 101);
    let token = link_token(&again);
    assert_eq!(putemu.get(&format!("/v2/public_share?id={token}")).0, 200);
    let url = putemu
        .get(&format!(
            "/v2/public_share/files/1001/url?oauth_token={token}"
        ))
        .1["url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(status(&url), 200);
    assert_eq!(revoke(&putemu, &again), 200);
    assert_eq!(putemu.get(&format!("/v2/public_share?id={token}")).0, 401);
    assert_eq!(
        putemu
            .get(&format!("/v2/public_share/files/list?oauth_token={token}"))
            .0,
        401
    );
    assert_eq!(status(&url), 401);
}

#[test]
fn a_guest_token_opens_only_the_link() {
    let putemu = Putemu::start(&[]);
    let link = share(&putemu, 1001);
    let token = link_token(&link).to_owned();
    for path in [
        format!("/v2/public_share/list?oauth_token={token}"),
        format!("/v2/public_share/list?id={token}"),
        format!("/v2/files/list?oauth_token={token}"),
        format!("/v2/account/info?oauth_token={token}"),
    ] {
        assert_eq!(putemu.get(&path).0, 401, "{path}");
    }
    for path in [
        "/v2/public_share".to_owned(),
        "/v2/public_share/files/list?parent_id=1001".to_owned(),
    ] {
        assert_eq!(putemu.read(&path).0, 401, "{path}");
    }

    let bearer = format!("Bearer {token}");
    let headers = [("authorization", bearer.as_str())];
    let (status, url) = putemu.send("GET", "/v2/public_share/files/1001/url", &headers, "");
    assert_eq!(status, 200);
    assert!(url["url"].as_str().unwrap().contains(&token));
}
