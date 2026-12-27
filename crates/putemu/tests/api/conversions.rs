use crate::common::{Putemu, VIDEO};
use serde_json::{Value, json};

#[test]
fn rejects_mp4_status_for_a_folder() {
    let putemu = Putemu::start(&[]);
    let (status, error) = putemu.read("/v2/files/101/mp4");
    assert_eq!((status, &error["error_type"]), (400, &json!("NotFile")));
}

/// Downloads a video that put.io converts before it plays.
fn add_video(putemu: &Putemu, name: &str) -> u64 {
    putemu.at("09:00:00");
    let url = format!("https://example.com/{name}");
    let added = putemu.post(
        "/v2/transfers/add",
        &json!({ "url": url, "save_parent_id": 102 }),
    );
    putemu.at("10:00:00");
    let id = &added.1["transfer"]["id"];
    let transfer = putemu.read(&format!("/v2/transfers/{id}")).1;
    transfer["transfer"]["file_id"].as_u64().unwrap()
}

fn file(putemu: &Putemu, id: u64) -> Value {
    let path = format!("/v2/files/{id}?mp4_status=1&mp4_stream_url=1");
    putemu.read(&path).1["file"].clone()
}

fn queue(putemu: &Putemu) -> Value {
    putemu.read("/v2/mp4/queue").1["mp4s"].clone()
}

#[test]
fn a_video_gets_a_copy_that_plays() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "Tide.mkv");
    let before = file(&putemu, id);
    assert_eq!(
        json!([
            before["need_convert"],
            before["is_mp4_available"],
            before["mp4_size"]
        ]),
        json!([true, false, null])
    );
    assert_eq!(before.get("mp4_stream_url"), None);
    let mp4 = format!("/v2/files/{id}/mp4");
    let save = format!("/v2/files/{id}/put-mp4-to-my-folders");
    assert_eq!(putemu.read(&save).1["error_type"], "MP4_NOT_FOUND");

    let queued = json!({ "id": id, "status": "IN_QUEUE" });
    assert_eq!(putemu.post(&mp4, &json!({})).1["mp4"], queued);
    putemu.at("10:00:07");
    let half = json!({ "id": id, "percent_done": 50, "status": "CONVERTING" });
    assert_eq!(putemu.read(&mp4).1["mp4"], half);
    assert_eq!(putemu.post(&mp4, &json!({})).1["mp4"], half);
    let mut named = half;
    named["name"] = json!("Tide.mkv");
    assert_eq!(queue(&putemu), json!([named]));

    putemu.at("10:00:12");
    let done = json!({
        "id": id, "percent_done": 100, "size": VIDEO.len(), "status": "COMPLETED",
    });
    assert_eq!(putemu.read(&mp4).1["mp4"], done);
    assert_eq!(queue(&putemu), json!([]));
    let after = file(&putemu, id);
    assert_eq!(
        json!([after["is_mp4_available"], after["mp4_size"]]),
        json!([true, VIDEO.len()])
    );
    let url = after["mp4_stream_url"].as_str().unwrap();
    let mut reply = ureq::get(url).call().unwrap();
    assert!(reply.body_mut().read_to_vec().unwrap() == VIDEO);

    assert_eq!(putemu.read(&save).0, 200);
    assert_eq!(putemu.names(102), ["Low Tide", "Tide.mkv", "Tide.mp4"]);
}

#[test]
fn a_conversion_can_fail_and_start_again() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "fail.mkv");
    let mp4 = format!("/v2/files/{id}/mp4");
    putemu.post(&mp4, &json!({}));
    putemu.at("10:01:00");
    let failed = json!({ "id": id, "status": "ERROR" });
    assert_eq!(putemu.read(&mp4).1["mp4"], failed);
    assert_eq!(file(&putemu, id)["is_mp4_available"], false);
    assert_eq!(queue(&putemu), json!([]));
    let again = json!({ "id": id, "status": "IN_QUEUE" });
    assert_eq!(putemu.post(&mp4, &json!({})).1["mp4"], again);
}

#[test]
fn a_conversion_can_fail_in_the_start_reply() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "Fail-start.mkv");
    let mp4 = format!("/v2/files/{id}/mp4");
    let start = || putemu.post(&mp4, &json!({}));
    let failed = json!({ "id": id, "status": "ERROR" });
    let reply = json!({ "status": "OK", "mp4": failed });
    assert_eq!(start(), (200, reply.clone()));
    assert_eq!(queue(&putemu), json!([]));
    putemu.at("10:01:00");
    assert_eq!(putemu.read(&mp4).1, reply);
    assert_eq!(file(&putemu, id)["is_mp4_available"], false);
    assert_eq!(start().1, reply);

    let rename = json!({ "file_id": id, "name": "Tide.mkv" });
    assert_eq!(putemu.post("/v2/files/rename", &rename).0, 200);
    assert_eq!(putemu.read(&mp4).1["mp4"], failed);
    assert_eq!(start().1["mp4"]["status"], "IN_QUEUE");
    assert_eq!(queue(&putemu)[0]["id"], id);
    putemu.at("10:01:12");
    assert_eq!(putemu.read(&mp4).1["mp4"]["status"], "COMPLETED");
}

#[test]
fn converts_the_videos_of_chosen_folders() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "Tide.mkv");
    let convert = |ids: &str| {
        let sent = putemu.post("/v2/files/convert_mp4", &json!({ "file_ids": ids }));
        sent.1["count"].clone()
    };
    assert_eq!(convert("101,1001"), 0);
    assert_eq!(convert("102"), 1);
    assert_eq!(convert(&format!("102,{id}")), 0);
    assert_eq!(queue(&putemu)[0]["id"], id);
    let none = json!({ "id": 1001, "status": "NOT_AVAILABLE" });
    assert_eq!(putemu.post("/v2/files/1001/mp4", &json!({})).1["mp4"], none);
    let text = putemu.post("/v2/files/1002/mp4", &json!({}));
    assert_eq!(
        (text.0, &text.1["error_type"]),
        (400, &json!("INVALID_MEDIA"))
    );
}

#[test]
fn a_client_cancels_a_conversion() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "Tide.mkv");
    let mp4 = format!("/v2/files/{id}/mp4");
    let headers = [("authorization", "Bearer putemu-token")];
    let delete = || {
        let (status, body) = putemu.send("DELETE", &mp4, &headers, "");
        (status, body["error_type"].clone())
    };
    assert_eq!(delete(), (400, json!("MP4_NOT_FOUND")));
    // One is on its way, and one is done.
    for time in ["10:00:07", "11:00:00"] {
        putemu.at("10:00:00");
        putemu.post(&mp4, &json!({}));
        putemu.at(time);
        assert_eq!(delete(), (200, Value::Null));
        putemu.at("12:00:00");
        let none = json!({ "id": id, "status": "NOT_AVAILABLE" });
        assert_eq!(putemu.read(&mp4).1["mp4"], none);
        assert_eq!(queue(&putemu), json!([]));
        assert_eq!(file(&putemu, id)["is_mp4_available"], false);
    }
}
