use crate::common::Putemu;
use serde_json::{Value, json};

fn records(world: &Putemu) -> Value {
    let (status, records) = world.control("GET", "records", &Value::Null);
    assert_eq!(status, 200, "{records}");
    records
}

#[test]
fn a_world_records_only_when_a_test_asks() {
    let putemu = Putemu::start(&[]);
    let (status, error) = putemu.control("GET", "records", &Value::Null);
    assert_eq!(status, 400);
    assert!(error["error"].as_str().unwrap().contains("--record"));

    let world = putemu.world(&json!({ "record": true }));
    let bearer = format!("Bearer {}", world.token);
    world.send(
        "POST",
        "/v2/files/1001/start-from/set?source=tv",
        &[
            ("authorization", &bearer),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        "time=30&note=a%20b&raw={%20%22b%22:1.0,%22a%22:[]%20}",
    );
    world.send("PUT", "/v2/nothing", &[], r#"{"value":{"on":true}}"#);
    let expected = json!([
        {
            "method": "POST",
            "path": "/v2/files/1001/start-from/set",
            "query": { "source": "tv" },
            "form": { "time": "30", "note": "a b", "raw": "{ \"b\":1.0,\"a\":[] }" },
            "json": null,
            "body_missing": null,
            "authorization": bearer,
        },
        {
            "method": "PUT",
            "path": "/v2/nothing",
            "query": {},
            "form": { "value": "{\"on\":true}" },
            "json": { "value": { "on": true } },
            "body_missing": null,
            "authorization": null,
        },
    ]);
    assert_eq!(records(&world)["requests"], expected);

    let unauthorized = world.get("/_putemu/records");
    assert_eq!(unauthorized.0, 403);
    let log = json!(world.log(&[])).to_string();
    assert!(!log.contains(&world.token) && !log.contains("a b"), "{log}");

    world.control("POST", "reset", &Value::Null);
    assert_eq!(records(&world)["requests"], json!([]));
    world.get("/v2/nothing");
    assert_eq!(records(&world)["requests"].as_array().unwrap().len(), 1);
}

#[test]
fn a_token_from_elsewhere_stays_secret() {
    let putemu = Putemu::start(&["--record"]);
    let secret = "a-real-token";
    let query = format!("/v2/files/list?oauth_token={secret}");
    for header in [
        "Bearer a-real-token",
        "token a-real-token",
        "Basic a-real-token",
        "a-real-token",
        "a-real-token x",
        "Bearer  a-real-token",
    ] {
        putemu.send("GET", &query, &[("authorization", header)], "");
    }
    let field = json!({
        "oauth_token": secret,
        "access_token": [secret],
        "value": [{ "oauth_token": secret, "access_token": "putemu-token" }],
        "text": json!({ "oauth_token": secret }).to_string(),
    })
    .to_string();
    putemu.send("POST", "/v2/files/list", &[], &field);
    let form = ("content-type", "application/x-www-form-urlencoded");
    let body = format!("oauth_token={secret}&access_token=putemu-token");
    putemu.send("POST", "/v2/files/list", &[form], &body);
    putemu.get(&format!("/v2/public_share?id={secret}"));

    let records = records(&putemu)["requests"].clone();
    assert!(!records.to_string().contains(secret), "{records}");
    let headers: Vec<_> = (0..6)
        .map(|i| records[i]["authorization"].clone())
        .collect();
    assert_eq!(
        headers,
        [
            "Bearer unknown",
            "token unknown",
            "Basic unknown",
            "unknown",
            "unknown",
            "Bearer unknown"
        ]
    );
    assert_eq!(records[0]["query"]["oauth_token"], "unknown");
    assert_eq!(records[8]["query"]["id"], "unknown");
    let known = json!({ "oauth_token": "unknown", "access_token": "putemu-token" });
    assert_eq!(records[7]["form"], known);
    assert_eq!(records[6]["json"]["value"], json!([known]));
    assert_eq!(records[6]["form"]["value"], json!([known]).to_string());
}

#[test]
fn a_record_shows_which_link_a_client_used() {
    let putemu = Putemu::start(&["--record"]);
    let path = putemu.video.strip_prefix(&putemu.url).unwrap();
    putemu.control("POST", "links/expire", &Value::Null);
    assert_eq!(putemu.get(path).0, 401);
    let new = putemu.read("/v2/account/info?download_token=1").1;
    let new = &new["info"]["download_token"];
    putemu.get(&format!(
        "/v2/files/1001/stream?oauth_token={}",
        new.as_str().unwrap()
    ));
    let records = records(&putemu)["requests"].clone();
    assert_eq!(records[0]["query"]["oauth_token"], "putemu-download-token");
    assert_eq!(&records[2]["query"]["oauth_token"], new);
}

#[test]
fn a_record_says_why_its_body_is_missing() {
    let putemu = Putemu::start(&["--record"]);
    let large = format!("time={}", "9".repeat(1024 * 1024));
    let many: String = (0..300).map(|i| format!("{i}=1&")).collect();
    let form = "application/x-www-form-urlencoded";
    let json_type = "application/json";
    let path = "/v2/files/1001/start-from/set?source=tv";
    for (kind, body, status, reason) in [
        (form, &*large, 413, Some("more than 1048576 bytes")),
        (json_type, "[]", 400, Some("not a JSON object")),
        ("text/plain", "x", 501, Some("text/plain")),
        (form, &*many, 413, None),
    ] {
        let headers = [("authorization", "Bearer real"), ("content-type", kind)];
        assert_eq!(putemu.send("POST", path, &headers, body).0, status);
        let record = records(&putemu)["requests"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(record["method"], "POST");
        assert_eq!(record["path"], "/v2/files/1001/start-from/set");
        assert_eq!(record["query"], json!({ "source": "tv" }));
        assert_eq!(record["authorization"], "Bearer unknown");
        match reason {
            Some(reason) => assert!(
                record["body_missing"].as_str().unwrap().contains(reason),
                "{record}"
            ),
            None => assert_eq!(record["form"]["299"], "1"),
        }
    }
    assert_eq!(records(&putemu)["requests"].as_array().unwrap().len(), 4);
}

#[test]
fn records_have_a_limit() {
    let putemu = Putemu::start(&["--record"]);
    let form = [("content-type", "application/x-www-form-urlencoded")];
    let large = format!("time={}", "9".repeat(900_000));
    for _ in 0..12 {
        putemu.send("POST", "/v2/files/1001/start-from/set", &form, &large);
    }
    let records = records(&putemu);
    let kept = records["requests"].as_array().unwrap().len() as u64;
    assert_eq!(records["dropped"], 12 - kept);
    assert!((5..12).contains(&kept), "{kept}");
}
