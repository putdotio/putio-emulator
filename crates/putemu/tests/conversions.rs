mod common;

use common::{Putemu, VIDEO};
use serde_json::{Value, json};

fn at(putemu: &Putemu, time: &str) {
    let now = json!({ "now": format!("2030-01-01T{time}Z") });
    assert_eq!(putemu.control("POST", "clock", &now).0, 200);
}

fn get(putemu: &Putemu, path: &str) -> (u16, Value) {
    let sign = if path.contains('?') { '&' } else { '?' };
    putemu.get(&format!("{path}{sign}oauth_token={}", putemu.token))
}

fn post(putemu: &Putemu, path: &str, body: &Value) -> (u16, Value) {
    let path = format!("{path}?oauth_token={}", putemu.token);
    putemu.send("POST", &path, &[], &body.to_string())
}

/// Downloads a video that put.io converts before it plays.
fn add_video(putemu: &Putemu, name: &str) -> u64 {
    at(putemu, "09:00:00");
    let url = format!("https://example.com/{name}");
    let added = post(
        putemu,
        "/v2/transfers/add",
        &json!({ "url": url, "save_parent_id": 102 }),
    );
    at(putemu, "10:00:00");
    let id = &added.1["transfer"]["id"];
    let transfer = get(putemu, &format!("/v2/transfers/{id}")).1;
    transfer["transfer"]["file_id"].as_u64().unwrap()
}

fn file(putemu: &Putemu, id: u64) -> Value {
    let path = format!("/v2/files/{id}?mp4_status=1&mp4_stream_url=1");
    get(putemu, &path).1["file"].clone()
}

fn queue(putemu: &Putemu) -> Value {
    get(putemu, "/v2/mp4/queue").1["mp4s"].clone()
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
    assert_eq!(get(&putemu, &save).1["error_type"], "MP4_NOT_FOUND");

    let queued = json!({ "id": id, "status": "IN_QUEUE" });
    assert_eq!(post(&putemu, &mp4, &json!({})).1["mp4"], queued);
    at(&putemu, "10:00:07");
    let half = json!({ "id": id, "percent_done": 50, "status": "CONVERTING" });
    assert_eq!(get(&putemu, &mp4).1["mp4"], half);
    assert_eq!(post(&putemu, &mp4, &json!({})).1["mp4"], half);
    let mut named = half;
    named["name"] = json!("Tide.mkv");
    assert_eq!(queue(&putemu), json!([named]));

    at(&putemu, "10:00:12");
    let done = json!({
        "id": id, "percent_done": 100, "size": VIDEO.len(), "status": "COMPLETED",
    });
    assert_eq!(get(&putemu, &mp4).1["mp4"], done);
    assert_eq!(queue(&putemu), json!([]));
    let after = file(&putemu, id);
    assert_eq!(
        json!([after["is_mp4_available"], after["mp4_size"]]),
        json!([true, VIDEO.len()])
    );
    let url = after["mp4_stream_url"].as_str().unwrap();
    let mut reply = ureq::get(url).call().unwrap();
    assert!(reply.body_mut().read_to_vec().unwrap() == VIDEO);

    assert_eq!(get(&putemu, &save).0, 200);
    let shows = get(&putemu, "/v2/files/list?parent_id=102").1["files"].clone();
    let names = shows.as_array().unwrap().iter();
    let names: Vec<_> = names.map(|file| file["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Low Tide", "Tide.mkv", "Tide.mp4"]);
}

#[test]
fn a_conversion_can_fail_and_start_again() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "fail.mkv");
    let mp4 = format!("/v2/files/{id}/mp4");
    post(&putemu, &mp4, &json!({}));
    at(&putemu, "10:01:00");
    let failed = json!({ "id": id, "status": "ERROR" });
    assert_eq!(get(&putemu, &mp4).1["mp4"], failed);
    assert_eq!(file(&putemu, id)["is_mp4_available"], false);
    assert_eq!(queue(&putemu), json!([]));
    let again = json!({ "id": id, "status": "IN_QUEUE" });
    assert_eq!(post(&putemu, &mp4, &json!({})).1["mp4"], again);
}

#[test]
fn converts_the_videos_of_chosen_folders() {
    let putemu = Putemu::start(&[]);
    let id = add_video(&putemu, "Tide.mkv");
    let convert = |ids: &str| {
        let sent = post(
            &putemu,
            "/v2/files/convert_mp4",
            &json!({ "file_ids": ids }),
        );
        sent.1["count"].clone()
    };
    assert_eq!(convert("101,1001"), 0);
    assert_eq!(convert("102"), 1);
    assert_eq!(convert(&format!("102,{id}")), 0);
    assert_eq!(queue(&putemu)[0]["id"], id);
    let none = json!({ "id": 1001, "status": "NOT_AVAILABLE" });
    assert_eq!(
        post(&putemu, "/v2/files/1001/mp4", &json!({})).1["mp4"],
        none
    );
    let text = post(&putemu, "/v2/files/1002/mp4", &json!({}));
    assert_eq!(
        (text.0, &text.1["error_type"]),
        (400, &json!("INVALID_MEDIA"))
    );
}
