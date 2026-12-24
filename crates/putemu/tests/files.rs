mod common;

use common::Putemu;
use serde_json::{Value, json};

const FILMS: u64 = 101;
const SHOWS: u64 = 102;
const LOW_TIDE: u64 = 103;
const VIDEO: u64 = 1001;

fn post(putemu: &Putemu, path: &str, body: Value) -> (u16, Value) {
    let token = [("authorization", "Bearer putemu-token")];
    putemu.send("POST", path, &token, &body.to_string())
}

fn names(putemu: &Putemu, path: &str) -> Vec<String> {
    let (status, body) = putemu.get(&format!("{path}&oauth_token=putemu-token"));
    assert_eq!(status, 200, "{path}");
    let files = body["files"].as_array().unwrap().iter();
    files
        .map(|file| file["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_folder_never_moves_into_itself() {
    let putemu = Putemu::start(&[]);
    for target in [SHOWS, LOW_TIDE] {
        let form = json!({ "file_ids": SHOWS.to_string(), "parent_id": target });
        let (status, body) = post(&putemu, "/v2/files/move", form);
        assert_eq!(status, 200);
        assert_eq!(body["errors"][0]["id"], SHOWS, "{target}: {body}");
        let list = format!("/v2/files/list?breadcrumbs=1&parent_id={LOW_TIDE}");
        assert_eq!(names(&putemu, &list).len(), 2);
        assert_eq!(names(&putemu, "/v2/files/list?parent_id=0").len(), 2);
    }
}

#[test]
fn a_cursor_selects_all_files_except_some() {
    let putemu = Putemu::start(&[]);
    let list = format!("/v2/files/list?parent_id={FILMS}&per_page=1&oauth_token=putemu-token");
    let cursor = putemu.get(&list).1["cursor"].clone();
    let form = json!({ "cursor": cursor, "exclude_ids": VIDEO.to_string(), "parent_id": SHOWS });
    assert_eq!(post(&putemu, "/v2/files/move", form).1["errors"], json!([]));
    let films = format!("/v2/files/list?parent_id={FILMS}");
    assert_eq!(names(&putemu, &films), ["Northbound (2019).mp4"]);
    let shows = format!("/v2/files/list?parent_id={SHOWS}");
    let moved = ["Low Tide", "Northbound (2019).en.srt"];
    assert_eq!(names(&putemu, &shows), moved);
}

#[test]
fn a_file_goes_to_the_trash_and_comes_back() {
    let putemu = Putemu::start(&[]);
    let films = json!({ "file_ids": FILMS.to_string() });
    let trash = "/v2/trash/list?per_page=50";
    let root = "/v2/files/list?parent_id=0";

    assert_eq!(post(&putemu, "/v2/files/delete", films.clone()).0, 200);
    assert_eq!(names(&putemu, trash), ["Films"]);
    assert_eq!(names(&putemu, root), ["Shows"]);
    assert_eq!(post(&putemu, "/v2/trash/restore", films.clone()).0, 200);
    assert_eq!(names(&putemu, root), ["Films", "Shows"]);
    assert_eq!(
        names(&putemu, &format!("/v2/files/list?parent_id={FILMS}")).len(),
        2
    );

    assert_eq!(post(&putemu, "/v2/files/delete", films).0, 200);
    assert_eq!(post(&putemu, "/v2/trash/empty", json!({})).0, 200);
    assert_eq!(names(&putemu, trash), Vec::<String>::new());

    let settings = json!({ "trash_enabled": false });
    assert_eq!(post(&putemu, "/v2/account/settings", settings).0, 200);
    let shows = json!({ "file_ids": SHOWS.to_string() });
    assert_eq!(post(&putemu, "/v2/files/delete", shows).0, 200);
    assert_eq!(names(&putemu, trash), Vec::<String>::new());
    assert_eq!(names(&putemu, root), Vec::<String>::new());
}
