use crate::common::Putemu;
use serde_json::json;

const FILMS: u64 = 101;
const SHOWS: u64 = 102;
const LOW_TIDE: u64 = 103;
const VIDEO: u64 = 1001;

fn names(putemu: &Putemu, path: &str) -> Vec<String> {
    crate::common::names(&putemu.read(path).1)
}

#[test]
fn a_folder_never_moves_into_itself() {
    let putemu = Putemu::start(&[]);
    for target in [SHOWS, LOW_TIDE] {
        let form = json!({ "file_ids": SHOWS.to_string(), "parent_id": target });
        let (status, body) = putemu.post("/v2/files/move", &form);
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
    let folder = json!({ "name": "Zulu", "parent_id": FILMS });
    assert_eq!(putemu.post("/v2/files/create-folder", &folder).0, 200);
    let list = format!("/v2/files/list?parent_id={FILMS}&per_page=1");
    let (_, page) = putemu.read(&list);
    assert_eq!(crate::common::names(&page), ["Northbound (2019).en.srt"]);
    let cursor = page["cursor"].clone();
    let form = json!({ "cursor": cursor, "exclude_ids": VIDEO.to_string(), "parent_id": SHOWS });
    assert_eq!(putemu.post("/v2/files/move", &form).1["errors"], json!([]));
    let films = format!("/v2/files/list?parent_id={FILMS}");
    assert_eq!(names(&putemu, &films), ["Northbound (2019).mp4"]);
    let shows = format!("/v2/files/list?parent_id={SHOWS}");
    let moved = ["Low Tide", "Northbound (2019).en.srt", "Zulu"];
    assert_eq!(names(&putemu, &shows), moved);
    let low_tide = format!("/v2/files/list?parent_id={LOW_TIDE}");
    let episodes = ["Low Tide – Episode 1.mp4", "Low Tide – Episode 2.mp4"];
    assert_eq!(names(&putemu, &low_tide), episodes);
}

#[test]
fn a_file_goes_to_the_trash_and_comes_back() {
    let putemu = Putemu::start(&[]);
    let films = json!({ "file_ids": FILMS.to_string() });
    let trash = "/v2/trash/list?per_page=50";
    let root = "/v2/files/list?parent_id=0";

    assert_eq!(putemu.post("/v2/files/delete", &films).0, 200);
    assert_eq!(names(&putemu, trash), ["Films"]);
    assert_eq!(names(&putemu, root), ["Shows"]);
    assert_eq!(putemu.post("/v2/trash/restore", &films).0, 200);
    assert_eq!(names(&putemu, root), ["Films", "Shows"]);
    assert_eq!(
        names(&putemu, &format!("/v2/files/list?parent_id={FILMS}")).len(),
        2
    );

    assert_eq!(putemu.post("/v2/files/delete", &films).0, 200);
    assert_eq!(putemu.post("/v2/trash/empty", &json!({})).0, 200);
    assert_eq!(names(&putemu, trash), Vec::<String>::new());

    let settings = json!({ "trash_enabled": false });
    assert_eq!(putemu.post("/v2/account/settings", &settings).0, 200);
    let shows = json!({ "file_ids": SHOWS.to_string() });
    assert_eq!(putemu.post("/v2/files/delete", &shows).0, 200);
    assert_eq!(names(&putemu, trash), Vec::<String>::new());
    assert_eq!(names(&putemu, root), Vec::<String>::new());
}

#[test]
fn the_trash_keeps_what_a_client_excludes() {
    let putemu = Putemu::start(&[]);
    let folder = json!({ "name": "Zulu", "parent_id": 0 });
    let (status, created) = putemu.post("/v2/files/create-folder", &folder);
    assert_eq!(status, 200);
    let extra = created["file"]["id"].as_u64().unwrap();
    for id in [FILMS, SHOWS, extra] {
        let form = json!({ "file_ids": id.to_string() });
        assert_eq!(putemu.post("/v2/files/delete", &form).0, 200);
    }
    let (_, page) = putemu.read("/v2/trash/list?per_page=1");
    assert_eq!(crate::common::names(&page), ["Zulu"]);
    let form = json!({ "cursor": page["cursor"], "exclude_ids": SHOWS.to_string() });
    assert_eq!(putemu.post("/v2/trash/delete", &form).0, 200);
    assert_eq!(names(&putemu, "/v2/trash/list?per_page=50"), ["Shows"]);
    assert_eq!(
        names(&putemu, "/v2/files/list?parent_id=0"),
        Vec::<String>::new()
    );
}

#[test]
fn a_folder_comes_back_into_a_parent_that_comes_back_later() {
    let putemu = Putemu::start(&[]);
    for id in [LOW_TIDE, SHOWS] {
        putemu.post("/v2/files/delete", &json!({ "file_ids": id.to_string() }));
    }
    let both = json!({ "file_ids": format!("{LOW_TIDE},{SHOWS}") });
    assert_eq!(putemu.post("/v2/trash/restore", &both).0, 200);
    let shows = format!("/v2/files/list?parent_id={SHOWS}");
    assert_eq!(names(&putemu, &shows), ["Low Tide"]);
}

#[test]
fn a_form_saves_subtitle_languages_as_a_list() {
    let putemu = Putemu::start(&[]);
    let headers = [
        ("authorization", "Bearer putemu-token"),
        ("content-type", "application/x-www-form-urlencoded"),
    ];
    let path = "/v2/account/settings";
    let sent = putemu.send("POST", path, &headers, "subtitle_languages=eng,tur");
    assert_eq!(sent.0, 200);
    let (_, saved) = putemu.read(path);
    assert_eq!(
        saved["settings"]["subtitle_languages"],
        json!(["eng", "tur"])
    );
}

#[test]
fn a_restored_folder_never_shares_its_name() {
    let putemu = Putemu::start(&[]);
    let films = json!({ "file_ids": FILMS.to_string() });
    let create = |name: &str| {
        let form = json!({ "name": name, "parent_id": 0 });
        let (status, body) = putemu.post("/v2/files/create-folder", &form);
        assert_eq!(status, 200, "{name}");
        body["file"]["id"].as_u64().unwrap()
    };
    let restore_next_to_another = || {
        putemu.post("/v2/files/delete", &films);
        let other = create("Films");
        putemu.post("/v2/trash/restore", &films);
        let path = format!("/v2/files/{FILMS}");
        let name = putemu.read(&path).1["file"]["name"].clone();
        (other, name.as_str().unwrap().to_owned())
    };
    let (other, first) = restore_next_to_another();
    assert!(first.starts_with("Films "), "{first}");

    let other = json!({ "file_ids": other.to_string() });
    putemu.post("/v2/files/delete", &other);
    let form = json!({ "file_id": FILMS, "name": "Films" });
    assert_eq!(putemu.post("/v2/files/rename", &form).0, 200);
    create(&first);
    let (_, second) = restore_next_to_another();
    assert!(second.starts_with("Films "), "{second}");
    assert_ne!(first, second);
}
