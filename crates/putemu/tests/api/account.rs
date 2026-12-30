use std::io::Read;

use crate::common::Putemu;
use serde_json::{Value, json};

const LOGIN: &str = "/v2/oauth2/authorizations/clients/7?client_secret=x&client_name=Web";
/// `robin:putemu-password`
const GOOD: &str = "Basic cm9iaW46cHV0ZW11LXBhc3N3b3Jk";
/// `robin@example.com:new-password`
const CHANGED: &str = "Basic cm9iaW5AZXhhbXBsZS5jb206bmV3LXBhc3N3b3Jk";

fn login(putemu: &Putemu, header: &str) -> (u16, String) {
    let (status, body) = putemu.send("PUT", LOGIN, &[("authorization", header)], "");
    let token = body["access_token"].as_str().unwrap_or_default();
    (status, token.to_owned())
}

fn scope(putemu: &Putemu, token: &str) -> Value {
    let (_, body) = putemu.get(&format!("/v2/oauth2/validate?oauth_token={token}"));
    body["token_scope"].clone()
}

fn post(putemu: &Putemu, path: &str, token: &str, body: &Value) -> (u16, Value) {
    let header = format!("Bearer {token}");
    let headers = [("authorization", header.as_str())];
    putemu.send("POST", path, &headers, &body.to_string())
}

#[test]
fn rejects_an_invalid_callback_without_changing_settings() {
    let putemu = Putemu::start(&[]);
    let path = "/v2/account/settings";
    let valid = json!({"callback_url": "https://example.com/done", "dark_theme": false});
    assert_eq!(putemu.post(path, &valid).0, 200);
    let before = putemu.read(path).1;
    assert_eq!(before["settings"]["callback_url"], valid["callback_url"]);
    let invalid = json!({"callback_url": "not-a-url", "dark_theme": true});
    let (status, error) = putemu.post(path, &invalid);
    assert_eq!(
        (status, &error["error_type"]),
        (400, &json!("INVALID_CALLBACK_URL"))
    );
    assert_eq!(putemu.read(path).1, before);
    assert_eq!(putemu.post(path, &json!({"callback_url": ""})).0, 200);
    assert_eq!(putemu.read(path).1["settings"]["callback_url"], "");
}

#[test]
fn signs_in_with_the_one_password() {
    let putemu = Putemu::start(&[]);
    let (status, token) = login(&putemu, GOOD);
    assert_eq!((status, scope(&putemu, &token)), (200, json!("default")));
    for wrong in [CHANGED, "Basic !", "Basic cm9iaW4=", "Bearer putemu-token"] {
        assert_eq!(login(&putemu, wrong).0, 401, "{wrong}");
    }
}

#[test]
fn asks_for_a_code_after_two_factor_is_on() {
    let putemu = Putemu::start(&[]);
    let settings = |enable: bool, code: &str| {
        let body = json!({ "two_factor_enabled": { "enable": enable, "code": code } });
        let (status, body) = post(&putemu, "/v2/account/settings", "putemu-token", &body);
        (status, body["error_type"].clone())
    };
    let plain = |enabled: bool| {
        let body = json!({ "two_factor_enabled": enabled, "dark_theme": true });
        post(&putemu, "/v2/account/settings", "putemu-token", &body).0
    };
    assert_eq!((plain(false), plain(true)), (200, 501));
    let form = [
        ("authorization", "Bearer putemu-token"),
        ("content-type", "application/x-www-form-urlencoded"),
    ];
    let path = "/v2/account/settings";
    let sent = putemu.send("POST", path, &form, "two_factor_enabled=1");
    assert_eq!(sent.0, 501);
    let saved = putemu.get(&format!("{path}?oauth_token=putemu-token")).1;
    assert_eq!(saved["settings"]["dark_theme"], true);
    assert_eq!(settings(true, "000000"), (400, json!("invalid_code")));
    assert_eq!(settings(true, "123456").0, 200);

    let (_, half) = login(&putemu, GOOD);
    assert_eq!(scope(&putemu, &half), json!("two_factor"));
    let list = format!("/v2/files/list?oauth_token={half}");
    assert_eq!(putemu.get(&list).1["error_type"], "invalid_scope");
    assert_eq!(
        putemu
            .get(&format!("/v2/files/1001/stream?oauth_token={half}"))
            .0,
        401
    );

    let verify = |token: &str, code: &str| {
        let path = "/v2/two_factor/verify/totp";
        post(&putemu, path, token, &json!({ "code": code }))
    };
    assert_eq!(verify(&half, "000000").1["error_type"], "invalid_code");
    let codes = |method: &str, path: &str| -> Vec<Value> {
        let headers = [("authorization", "Bearer putemu-token")];
        let path = format!("/v2/two_factor/recovery_codes{path}");
        let (_, body) = putemu.send(method, &path, &headers, "");
        body["recovery_codes"]["codes"].as_array().unwrap().clone()
    };
    let old = codes("GET", "");
    let fresh = codes("POST", "/refresh");
    assert_ne!(old, fresh);
    assert_eq!(codes("GET", ""), fresh);
    for (place, code) in fresh.iter().enumerate() {
        let (_, half) = login(&putemu, GOOD);
        let code = code["code"].as_str().unwrap();
        assert_eq!((code.len(), code.find('-')), (9, Some(4)));
        assert_eq!(codes("GET", "")[place]["used_at"], Value::Null);
        assert_eq!(verify(&half, code).0, 200, "{code}");
        assert!(codes("GET", "")[place]["used_at"].is_string());
        let (_, half) = login(&putemu, GOOD);
        for wrong in [code, old[place]["code"].as_str().unwrap(), "aaaa-bbbb"] {
            let (status, body) = verify(&half, wrong);
            assert_eq!(
                (status, &body["error_type"]),
                (400, &json!("code_not_found"))
            );
        }
    }
    let (status, body) = verify(&half, "123456");
    assert_eq!(status, 200);
    assert_eq!(
        scope(&putemu, body["token"].as_str().unwrap()),
        json!("default")
    );
    assert_eq!(scope(&putemu, &half), Value::Null);
}

#[test]
fn a_new_password_signs_in_and_signs_others_out() {
    let putemu = Putemu::start(&[]);
    let forgot = |mail: &str| {
        let path = "/v2/registration/password/forgot";
        putemu
            .send("POST", path, &[], &json!({ "mail": mail }).to_string())
            .0
    };
    assert_eq!(
        (forgot("kim@example.com"), forgot("robin@example.com")),
        (200, 200)
    );
    let reset = |key: &str| {
        let body = json!({ "key": key, "password": "new-password" });
        putemu.send(
            "POST",
            "/v2/registration/password/reset",
            &[],
            &body.to_string(),
        )
    };
    assert_eq!(reset("nope").1["error_type"], "INVALID_PASSWORD_RESET_KEY");
    let (_, body) = reset("putemu-reset-key");
    let token = body["access_token"].as_str().unwrap();
    assert_eq!(
        (login(&putemu, GOOD).0, login(&putemu, CHANGED).0),
        (401, 200)
    );

    let all = "/v2/oauth/clients/delete-all";
    assert_eq!(post(&putemu, all, token, &json!({})).0, 200);
    assert_eq!(scope(&putemu, token), json!("default"));
    assert_eq!(scope(&putemu, "putemu-token"), Value::Null);
}

#[test]
fn lists_and_ends_sessions() {
    let putemu = Putemu::start(&[]);
    let (_, code) = putemu.get("/v2/oauth2/oob/code?app_id=9&client_name=TV");
    let code = json!({ "code": code["code"] });
    let (_, linked) = post(&putemu, "/v2/oauth2/oob/code", "putemu-token", &code);
    assert_eq!(
        (&linked["app"]["id"], &linked["app"]["name"]),
        (&json!(9), &json!("TV"))
    );

    let ids = |path: &str, list: &str| -> Vec<Value> {
        let (_, body) = putemu.get(&format!("{path}?oauth_token=putemu-token"));
        let items = body[list].as_array().unwrap().iter();
        items.map(|item| item["id"].clone()).collect()
    };
    let clients = || ids("/v2/oauth/clients/", "clients");
    let apps = || ids("/v2/oauth/grants/", "apps");
    assert_eq!(
        (clients(), apps()),
        (vec![json!(1), json!(2)], vec![json!(1), json!(9)])
    );
    putemu.control("POST", "clock", &json!({ "now": "2030-03-04T05:06:07Z" }));
    let (_, other) = login(&putemu, GOOD);
    let revoke = |path: &str| post(&putemu, path, "putemu-token", &json!({})).0;
    let (_, sessions) = putemu.get("/v2/oauth/clients/?oauth_token=putemu-token");
    let created = &sessions["clients"][2]["created_at"];
    assert_eq!(created, "2030-03-04T05:06:07");
    let last_used = |place: usize| sessions["clients"][place]["last_used_at"].clone();
    assert_eq!(last_used(0), "2030-03-04T05:06:07");
    assert_eq!(last_used(1), Value::Null);
    assert_eq!(revoke("/v2/oauth/clients/3/delete"), 200);
    assert_eq!(scope(&putemu, &other), Value::Null);
    assert_eq!(revoke("/v2/oauth/grants/9/delete"), 200);
    assert_eq!((clients(), apps()), (vec![json!(1)], vec![json!(1)]));
    let (_, late) = login(&putemu, GOOD);
    assert_eq!(revoke("/v2/oauth/grants/logout"), 200);
    assert_eq!(scope(&putemu, "putemu-token"), Value::Null);

    putemu.control("POST", "reset", &Value::Null);
    assert_eq!(scope(&putemu, &late), Value::Null);
    assert_eq!(scope(&putemu, "putemu-token"), json!("default"));
}

#[test]
fn an_invalid_history_flag_does_not_erase_events() {
    let putemu = Putemu::start(&[]);
    let history = || putemu.read("/v2/events/list").1;
    let original = history();
    let headers = [
        ("authorization", "Bearer putemu-token"),
        ("content-type", "application/x-www-form-urlencoded"),
    ];
    let path = "/v2/account/settings";
    let save = |body| putemu.send("POST", path, &headers, body);
    let (status, error) = save("history_enabled=typo");
    assert_eq!(status, 400);
    assert_eq!(error["error_type"], "INVALID_VALUE");
    assert_eq!(putemu.read(path).1["settings"]["history_enabled"], true);
    assert_eq!(history(), original);
    assert_eq!(save("history_enabled=0").0, 200);
    assert_eq!(history()["events"], json!([]));
}

#[test]
fn history_pages_survive_removing_the_boundary_event() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let finish_transfer = |time| {
        let body = json!({ "url": "https://example.com/film.mp4" });
        assert_eq!(putemu.post("/v2/transfers/add", &body).0, 200);
        putemu.at(time);
    };
    let page = |query: &str| {
        let (status, body) = putemu.read(&format!("/v2/events/list?{query}"));
        assert_eq!(status, 200);
        let events = body["events"].as_array().unwrap();
        let ids: Vec<_> = events
            .iter()
            .map(|event| event["id"].as_u64().unwrap())
            .collect();
        (ids, body["has_more"].as_bool().unwrap())
    };
    assert_eq!(page("per_page=2"), (vec![3, 2], true));
    assert_eq!(page("before=2&per_page=1"), (vec![1], false));

    assert_eq!(putemu.post("/v2/events/delete/2", &json!({})).0, 200);
    assert_eq!(page("before=2&per_page=1"), (vec![1], false));
    assert_eq!(page("per_page=2"), (vec![3, 1], false));

    assert_eq!(putemu.post("/v2/events/delete/3", &json!({})).0, 200);
    finish_transfer("10:00:14");
    assert_eq!(page("per_page=2"), (vec![4, 1], false));
    assert_eq!(page("before=3"), (vec![1], false));

    let (status, reply) = putemu.post("/v2/events/delete", &json!({}));
    assert_eq!(status, 200);
    assert_eq!(reply["success"], "OK");
    assert_eq!(page("per_page=2"), (vec![], false));
    finish_transfer("10:00:28");
    assert_eq!(page("per_page=2"), (vec![5], false));
    assert_eq!(page("before=4"), (vec![], false));
}

#[test]
fn clears_only_what_the_client_names() {
    let putemu = Putemu::start(&[]);
    let count = |path: &str, list: &str| {
        let (_, body) = putemu.get(&format!("{path}?oauth_token=putemu-token"));
        body[list].as_array().unwrap().len()
    };
    let counts = || {
        (
            count("/v2/events/list", "events"),
            count("/v2/files/list", "files"),
            count("/v2/friends/list", "friends"),
        )
    };
    assert_eq!(counts(), (3, 2, 1));
    let send = |path: &str, body: Value| post(&putemu, path, "putemu-token", &body);
    assert_eq!(send("/v2/events/delete/2", json!({})).1["success"], "OK");
    assert_eq!(counts(), (2, 2, 1));
    send(
        "/v2/account/clear",
        json!({ "history": true, "files": false }),
    );
    assert_eq!(counts(), (0, 2, 1));
    send(
        "/v2/account/clear",
        json!({ "files": true, "friends": true, "trash": true }),
    );
    assert_eq!(counts(), (0, 0, 0));
}

#[test]
fn refuses_a_setting_that_it_would_drop() {
    let putemu = Putemu::start(&[]);
    let path = "/v2/account/settings";
    let save = |body: &Value| post(&putemu, path, "putemu-token", body);
    let theme = || {
        let (_, body) = putemu.get(&format!("{path}?oauth_token=putemu-token"));
        body["settings"]["dark_theme"].clone()
    };
    for name in ["username", "mail", "password", "current_password", "nope"] {
        let (status, body) = save(&json!({ name: "x", "dark_theme": true }));
        assert_eq!((status, theme()), (501, json!(false)), "{name}");
        assert!(body["error_message"].as_str().unwrap().contains(name));
    }
    for (percent, status) in [(0, 200), (100, 200), (101, 400)] {
        let body = json!({ "played_threshold_percent": percent });
        assert_eq!(save(&body).0, status, "{percent}");
    }
    let (_, body) = putemu.get("/v2/payment/info?oauth_token=putemu-token");
    for name in ["extend_30", "extend_365", "pending_bitpay"] {
        assert_eq!(body[name], Value::Null, "{name}");
    }
}

#[test]
fn a_code_gives_its_token_once_also_when_the_reply_gets_lost() {
    let putemu = Putemu::start(&["--approve-codes"]);
    let new_code = || {
        let (_, code) = putemu.get("/v2/oauth2/oob/code?app_id=1");
        format!("/v2/oauth2/oob/code/{}", code["code"].as_str().unwrap())
    };
    let code = new_code();
    assert!(putemu.get(&code).1["oauth_token"].is_string());
    assert_eq!(putemu.get(&code).0, 404);

    let code = new_code();
    putemu.fault(&json!({ "operation": "auth.code.check", "effect": "lose_reply", "times": 1 }));
    let request = format!("GET {code} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    let mut reply = Vec::new();
    putemu.open(&request).read_to_end(&mut reply).unwrap();
    assert!(reply.is_empty());
    assert_eq!(putemu.get(&code).0, 404);
}

#[test]
fn a_code_ends_after_an_hour() {
    let putemu = Putemu::start(&[]);
    putemu.at("12:00:00");
    let (_, code) = putemu.get("/v2/oauth2/oob/code?app_id=1");
    let code = code["code"].as_str().unwrap();
    let check = format!("/v2/oauth2/oob/code/{code}");
    putemu.at("12:59:59");
    assert_eq!(putemu.get(&check).0, 200);
    putemu.at("13:00:00");
    assert_eq!(putemu.get(&check).0, 404);
    assert!(!putemu.run(&["approve", code]).status.success());
}

#[test]
fn a_code_needs_an_app() {
    let putemu = Putemu::start(&[]);
    for app in ["", "?app_id=0", "?app_id=tv"] {
        assert_eq!(
            putemu.get(&format!("/v2/oauth2/oob/code{app}")).0,
            400,
            "{app}"
        );
    }
}
