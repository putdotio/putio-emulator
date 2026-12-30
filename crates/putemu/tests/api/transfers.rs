use std::io::ErrorKind;
use std::net::TcpListener;

use crate::common::{Putemu, VIDEO};
use serde_json::{Value, json};

const LINK: &str = "https://example.com/films/Tide%20Pools.mp4";
const MAGNET: &str = "magnet:?xt=urn:btih:0000&dn=Night+Train";

fn add(putemu: &Putemu, url: &str) -> Value {
    let body = json!({ "url": url, "save_parent_id": 101 });
    let (status, sent) = putemu.post("/v2/transfers/add", &body);
    assert_eq!(status, 200, "{sent}");
    sent["transfer"]["id"].clone()
}

fn transfer(putemu: &Putemu, id: &Value) -> Value {
    putemu.read(&format!("/v2/transfers/{id}")).1["transfer"].clone()
}

fn progress(putemu: &Putemu, id: &Value) -> Value {
    let transfer = transfer(putemu, id);
    json!([
        transfer["status"],
        transfer["percent_done"],
        transfer["completion_percent"]
    ])
}

fn count(putemu: &Putemu) -> Value {
    putemu.read("/v2/transfers/count").1["count"].clone()
}

fn history(putemu: &Putemu) -> Vec<Value> {
    let (status, body) = putemu.read("/v2/events/list");
    assert_eq!(status, 200, "{body}");
    body["events"].as_array().unwrap().clone()
}

fn ids(body: &Value) -> Vec<Value> {
    let transfers = body["transfers"].as_array().unwrap();
    transfers.iter().map(|one| one["id"].clone()).collect()
}

#[test]
fn the_clock_finishes_a_transfer_and_its_file_plays() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let original = history(&putemu);
    let id = add(&putemu, LINK);
    for (time, expected) in [
        ("10:00:00", json!(["IN_QUEUE", 0, 0])),
        ("10:00:02", json!(["DOWNLOADING", 0, 0])),
        ("10:00:07", json!(["DOWNLOADING", 50, 0])),
        ("10:00:13", json!(["COMPLETING", 100, 50])),
        ("10:00:20", json!(["COMPLETED", 100, 100])),
    ] {
        putemu.at(time);
        assert_eq!(progress(&putemu, &id), expected, "{time}");
    }
    putemu.at("12:00:00");
    let done = transfer(&putemu, &id);
    assert_eq!(done["finished_at"], "2030-01-01T10:00:14");
    assert_eq!(done["userfile_exists"], true);

    let file = &done["file_id"];
    let details = putemu.read(&format!("/v2/files/{file}")).1["file"].clone();
    assert_eq!(
        json!([details["name"], details["parent_id"], details["size"]]),
        json!(["Tide Pools.mp4", 101, VIDEO.len()])
    );
    let events = history(&putemu);
    assert_eq!(events.len(), original.len() + 1);
    assert_eq!(&events[1..], original);
    assert_eq!(
        events[0],
        json!({
            "type": "transfer_completed",
            "id": 4,
            "user_id": 1,
            "created_at": "2030-01-01T10:00:14",
            "file_id": file,
            "source": LINK,
            "transfer_name": "Tide Pools.mp4",
            "transfer_size": VIDEO.len(),
        })
    );
    let playlist = format!("/v2/files/{file}/hls/media.m3u8");
    assert_eq!(putemu.read(&playlist).0, 200);

    putemu.at("09:00:00");
    assert_eq!(progress(&putemu, &id), json!(["COMPLETED", 100, 100]));
    putemu.post("/v2/files/delete", &json!({ "file_ids": file.to_string() }));
    assert_eq!(transfer(&putemu, &id)["userfile_exists"], false);
    assert_eq!(history(&putemu), events);
}

#[test]
fn history_records_only_transfers_that_finish_while_it_is_on() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let original = history(&putemu);
    let first = add(&putemu, LINK);
    let settings = "/v2/account/settings";
    let save = |enabled: bool| {
        let body = json!({ "history_enabled": enabled });
        assert_eq!(putemu.post(settings, &body).0, 200);
    };

    putemu.at("10:00:13");
    let invalid = json!({ "history_enabled": false, "played_threshold_percent": 101 });
    let (status, error) = putemu.post(settings, &invalid);
    assert_eq!(status, 400);
    assert_eq!(error["error_type"], "INVALID_VALUE");
    assert_eq!(putemu.read(settings).1["settings"]["history_enabled"], true);
    assert_eq!(history(&putemu), original);
    save(false);
    assert!(history(&putemu).is_empty());

    putemu.at("10:00:14");
    assert_eq!(transfer(&putemu, &first)["status"], "COMPLETED");
    assert!(history(&putemu).is_empty());
    let second = add(&putemu, MAGNET);
    putemu.at("10:00:27");
    save(true);
    assert!(history(&putemu).is_empty());

    putemu.at("10:00:28");
    let events = history(&putemu);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["file_id"], transfer(&putemu, &second)["file_id"]);
    assert_eq!(events[0]["source"], MAGNET);
    assert_eq!(events[0]["transfer_name"], "Night Train");
    assert!(events[0]["id"].as_u64().unwrap() > original[0]["id"].as_u64().unwrap());
    save(true);
    assert_eq!(history(&putemu), events);

    assert_eq!(putemu.control("POST", "reset", &Value::Null).0, 200);
    assert_eq!(history(&putemu), original);
}

#[test]
fn a_failed_transfer_can_start_again() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let good = add(&putemu, LINK);
    let bad = add(&putemu, "https://fail.example/film.mp4");
    putemu.at("10:01:00");
    let failed = transfer(&putemu, &bad);
    assert_eq!(
        (&failed["status"], &failed["file_id"]),
        (&json!("ERROR"), &Value::Null)
    );
    assert!(failed["error_message"].is_string());
    let retry = |id: &Value| putemu.post("/v2/transfers/retry", &json!({ "id": id }));
    assert_eq!(retry(&good).0, 403);
    assert_eq!(retry(&json!(1)).0, 404);
    let (status, again) = retry(&bad);
    assert_eq!(
        (status, &again["transfer"]["status"]),
        (200, &json!("IN_QUEUE"))
    );
    assert_eq!(again["transfer"]["error_message"], Value::Null);
    putemu.at("10:01:03");
    assert_eq!(progress(&putemu, &bad)[0], "DOWNLOADING");
}

#[test]
fn a_failed_transfer_says_the_reason_that_its_link_gives() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let chosen = add(
        &putemu,
        "https://fail.example/sample.mkv?reason=Source%20offline#part",
    );
    let plain = add(&putemu, "https://fail.example/sample.mkv");
    let blank = add(&putemu, "https://fail.example/sample.mkv?reason=%20");
    let good = add(
        &putemu,
        "https://example.com/films/Tide%20Pools.mp4?reason=Source%20offline",
    );
    let message = |id: &Value| transfer(&putemu, id)["error_message"].clone();
    assert_eq!(message(&chosen), Value::Null);
    putemu.at("10:00:07");
    assert_eq!(message(&chosen), json!("Source offline"));
    let default = json!("putemu fails every download from fail.example");
    assert_eq!(message(&plain), default);
    assert_eq!(message(&blank), default);
    assert_eq!(transfer(&putemu, &chosen)["name"], "sample.mkv");
    putemu.at("10:00:14");
    assert_eq!(transfer(&putemu, &good)["status"], "COMPLETED");
    assert_eq!(message(&good), Value::Null);

    let retry = json!({ "id": chosen });
    let (status, again) = putemu.post("/v2/transfers/retry", &retry);
    let cleared = again["transfer"]["error_message"].clone();
    assert_eq!((status, cleared), (200, Value::Null));
    putemu.at("10:00:21");
    assert_eq!(message(&chosen), json!("Source offline"));
}

#[test]
fn lists_the_newest_first_in_pages() {
    let putemu = Putemu::start(&[]);
    let mut added: Vec<_> = (0..5).map(|_| add(&putemu, MAGNET)).collect();
    let all = putemu.read("/v2/transfers/list").1;
    assert_eq!((ids(&all), &all["total"]), (added.clone(), &Value::Null));
    assert_eq!(putemu.read("/v2/transfers/list?per_page=0").1, all);
    assert_eq!(all["transfers"][0]["name"], "Night Train");
    assert_eq!(all["transfers"][0]["type"], "TORRENT");

    let mut page = putemu.read("/v2/transfers/list?per_page=2").1;
    assert_eq!(page["total"], 5);
    let mut found = ids(&page);
    while let Some(cursor) = page["cursor"].as_str() {
        let form = json!({ "cursor": cursor });
        page = putemu.post("/v2/transfers/list/continue", &form).1;
        assert!(ids(&page).len() <= 2, "{page}");
        found.extend(ids(&page));
    }
    added.reverse();
    assert_eq!(found, added);
    let wrong = json!({ "cursor": "nope" });
    assert_eq!(putemu.post("/v2/transfers/list/continue", &wrong).0, 400);
}

#[test]
fn cancels_and_cleans() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    assert_eq!(putemu.post("/v2/events/delete", &json!({})).0, 200);
    let (first, second) = (add(&putemu, LINK), add(&putemu, LINK));
    let failed = add(&putemu, "https://fail.example/");
    putemu.at("11:00:00");
    let active = add(&putemu, LINK);
    let files = [&second, &first].map(|id| transfer(&putemu, id)["file_id"].clone());
    let clean = |body: &Value| putemu.post("/v2/transfers/clean", body).1["deleted_ids"].clone();
    let both = json!({ "transfer_ids": format!("{first},{active}") });
    assert_eq!(clean(&both), json!([first]));
    assert_eq!(clean(&json!({})), json!([second]));
    assert_eq!(count(&putemu), 2);
    let cancel = json!({ "transfer_ids": active.to_string() });
    assert_eq!(putemu.post("/v2/transfers/cancel", &cancel).0, 200);
    putemu.at("12:00:00");
    assert_eq!(ids(&putemu.read("/v2/transfers/list").1), [failed]);
    let names = putemu.names(101);
    let is_new = |name: &&String| name.starts_with("Tide Pools");
    assert_eq!(names.iter().filter(is_new).count(), 2, "{names:?}");
    let events = history(&putemu);
    let completed: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "transfer_completed")
        .map(|event| event["file_id"].clone())
        .collect();
    assert_eq!(completed, files);
}

#[test]
fn clears_transfers_with_the_account() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    add(&putemu, LINK);
    putemu.at("11:00:00");
    let active = add(&putemu, LINK);
    let clear = |name: &str| putemu.post("/v2/account/clear", &json!({ name: true })).0;
    assert_eq!(clear("finished_transfers"), 200);
    assert_eq!(ids(&putemu.read("/v2/transfers/list").1), [active]);
    assert_eq!(clear("active_transfers"), 200);
    assert_eq!(count(&putemu), 0);
}

#[test]
fn says_which_links_are_wrong() {
    let putemu = Putemu::start(&[]);
    let urls = json!([
        { "url": LINK },
        { "url": "nope" },
        { "url": "" },
        { "url": MAGNET, "save_parent_id": 1001 },
        { "url": MAGNET, "save_parent_id": 999_999 },
    ]);
    let body = json!({ "urls": urls.to_string() });
    let (status, sent) = putemu.post("/v2/transfers/add-multi", &body);
    assert_eq!((status, ids(&sent).len()), (200, 1));
    let errors = sent["errors"].as_array().unwrap().iter();
    let errors: Vec<_> = errors
        .map(|error| error["error_type"].as_str().unwrap())
        .collect();
    let expected = [
        "UNSUPPORTED_URI_SCHEME",
        "EMPTY_URL",
        "PARENT_NOT_A_FOLDER",
        "PARENT_NOT_FOUND",
    ];
    assert_eq!(errors, expected);
    assert_eq!(count(&putemu), 1);
    for (urls, status) in [
        ("nope".to_owned(), 400),
        (
            json!([{ "url": LINK }, { "url": LINK, "save_parent_id": "101" }]).to_string(),
            400,
        ),
        (json!([{ "url": LINK, "new": 1 }]).to_string(), 501),
        (json!(vec![json!({ "url": LINK }); 101]).to_string(), 403),
    ] {
        let body = json!({ "urls": urls });
        assert_eq!(putemu.post("/v2/transfers/add-multi", &body).0, status);
    }
    assert_eq!(count(&putemu), 1);
}

#[test]
fn only_an_active_torrent_asks_its_trackers_again() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let (link, magnet) = (add(&putemu, LINK), add(&putemu, MAGNET));
    let ask = |id: &Value| {
        let (status, body) = putemu.post("/v2/transfers/reannounce", &json!({ "id": id }));
        (status, body["error_type"].clone())
    };
    assert_eq!(ask(&link), (400, json!("NOT_TORRENT")));
    assert_eq!(ask(&magnet), (200, Value::Null));
    putemu.at("11:00:00");
    assert_eq!(ask(&magnet), (400, json!("TORRENT_NOT_ACTIVE")));
}

#[test]
fn keeps_a_callback_address_and_never_calls_it() {
    let mut putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let callback = format!("http://{}/done", listener.local_addr().unwrap());
    let one = json!({ "url": LINK, "callback_url": callback });
    let failing = json!({ "url": "https://fail.example/", "callback_url": callback });
    let plain = json!({ "url": LINK, "callback_url": null });
    putemu.post("/v2/transfers/add", &one);
    let many = json!({ "urls": json!([one, failing, plain]).to_string() });
    assert_eq!(putemu.post("/v2/transfers/add-multi", &many).0, 200);
    putemu.at("11:00:00");
    let list = putemu.read("/v2/transfers/list").1["transfers"].clone();
    let found = [0, 1, 2, 3].map(|place| {
        let transfer = &list[place];
        json!([transfer["status"], transfer["callback_url"]])
    });
    let expected = [
        json!(["COMPLETED", callback]),
        json!(["COMPLETED", callback]),
        json!(["ERROR", callback]),
        json!(["COMPLETED", null]),
    ];
    assert_eq!(found, expected);
    let wrong = json!({ "urls": json!([{ "url": LINK, "callback_url": 1 }]).to_string() });
    assert_eq!(putemu.post("/v2/transfers/add-multi", &wrong).0, 400);
    assert_eq!(putemu.log(&["--unknown"]), Vec::<Value>::new());

    // After its end, every connection that it ever opened waits here.
    putemu.stop();
    listener.set_nonblocking(true).unwrap();
    let error = listener.accept().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
}
