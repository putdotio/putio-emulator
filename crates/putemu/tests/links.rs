mod common;

use std::io::{ErrorKind, Read};
use std::time::Duration;

use common::Putemu;
use serde_json::{Value, json};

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
