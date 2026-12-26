use std::io::Read;

use crate::common::{Putemu, STEADY};
use serde_json::{Value, json};

const TOKEN: &str = "oauth_token=putemu-token";
const SITE: (&str, &str) = ("origin", "https://example.com");

fn position(putemu: &Putemu) -> Value {
    let path = format!("/v2/files/1001/start-from?{TOKEN}");
    putemu.get(&path).1["start_from"].clone()
}

#[test]
fn another_website_changes_nothing_and_leaves_no_trace() {
    let putemu = Putemu::start(&[]);
    let set = format!("/v2/files/1001/start-from/set?{TOKEN}");
    let form = ("content-type", "application/x-www-form-urlencoded");
    let page = ("origin", "http://localhost:5173");
    assert_eq!(putemu.send("POST", &set, &[form, page], "time=30").0, 200);
    assert_eq!(putemu.send("POST", &set, &[form], "time=31").0, 200);

    let clear = format!("/v2/files/1001/start-from/delete?{TOKEN}");
    let image = ("sec-fetch-site", "cross-site");
    let refused = |method, path: &str, headers: &[_], body| {
        let (status, error) = putemu.send(method, path, headers, body);
        assert_eq!(error["error_type"], "PUTEMU_FOREIGN_REQUEST", "{headers:?}");
        assert_eq!(status, 403);
    };
    refused("POST", &set, &[form, SITE], "time=5");
    refused("POST", &set, &[form, ("origin", "null")], "time=5");
    refused("GET", &clear, &[image], "");
    refused("GET", &clear, &[("referer", "https://example.com/")], "");
    refused("GET", &clear, &[("host", "example.com")], "");
    refused("OPTIONS", &set, &[SITE], "");
    refused("GET", "/v2/nothing", &[SITE], "");

    assert_eq!(position(&putemu), 31);
    assert_eq!(putemu.log(&[]).len(), 3);
}

#[test]
fn another_website_gets_no_permission_to_read() {
    let putemu = Putemu::start(&[]);
    for (origin, expected) in [("https://example.com", false), ("http://127.0.0.1:1", true)] {
        let mut stream = putemu.open(&format!(
            "GET /v2/files/list?{TOKEN} HTTP/1.1\r\nHost: localhost\r\nOrigin: {origin}\r\n\
             Connection: close\r\n\r\n"
        ));
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let allowed = reply.to_lowercase().contains("access-control-allow-origin");
        assert_eq!(allowed, expected, "{reply}");
    }
}

#[test]
fn large_requests_leave_a_small_log() {
    let putemu = Putemu::start(&[]);
    let form = [("content-type", "application/x-www-form-urlencoded")];
    let set = format!("/v2/files/1001/start-from/set?{TOKEN}");
    let name = "n".repeat(1_000_000);
    let names: String = (0..100_000).map(|number| format!("n{number}&")).collect();
    for body in [name, names] {
        for _ in 0..10 {
            assert_eq!(putemu.send("POST", &set, &form, &body).0, 413);
        }
    }
    let path = format!("/v2/{}", "p".repeat(10_000));
    assert_eq!(putemu.get(&path).0, 501);
    let options: String = (0..150).map(|number| format!("&n{number}=1")).collect();
    assert_eq!(
        putemu.get(&format!("/v2/files/list?{TOKEN}{options}")).0,
        200
    );
    assert_eq!(
        putemu
            .get(&format!("/v2/files/list?{TOKEN}&x={}", "x".repeat(17_000)))
            .0,
        413
    );
    assert_eq!(position(&putemu), 0);

    let log = json!(putemu.log(&[]));
    assert_eq!(log.as_array().unwrap().len(), 24);
    assert!(log.to_string().len() < 12_000, "{}", log.to_string().len());
    assert_eq!(log[21]["unknown_options"][20], "and 130 more");
}

#[test]
fn a_config_has_an_end() {
    let putemu = Putemu::start(&[]);
    let set = |key: &str, value: &str| {
        let body = json!({ "value": value }).to_string();
        putemu
            .send_by(
                &STEADY,
                "PUT",
                &format!("/v2/config/{key}?{TOKEN}"),
                &[],
                &body,
            )
            .0
    };
    assert_eq!(set("large", &"x".repeat(100_000)), 413);
    let last = (0..2_000).find(|number| set(&format!("k{number}"), "x") != 200);
    assert_eq!(last, Some(1110));
    assert_eq!(set("k1", "y"), 200);
}

#[test]
fn a_request_cannot_write_to_the_terminal() {
    let putemu = Putemu::start(&[]);
    let fake = "x%0A200%20GET%20%20files.list%1B%5B2J%C2%9B2J";
    let path = format!("/v2/files/list?{TOKEN}&{fake}=1");
    assert_eq!(putemu.get(&path).0, 200);
    let port = putemu.url.rsplit(':').next().unwrap();
    for json in [&["--json"][..], &[]] {
        let output = crate::common::run(&[json, &["--port", port, "log"]].concat()).stdout;
        let text = String::from_utf8(output).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(!text.trim_end().contains(char::is_control), "{text:?}");
    }
}
