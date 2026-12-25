mod common;

use common::Putemu;
use serde_json::json;

#[test]
fn saves_the_whole_config() {
    let putemu = Putemu::start(&[]);
    let headers = [("authorization", "Bearer putemu-token")];
    let send = |body: &str| putemu.send("PUT", "/v2/config", &headers, body).0;
    assert_eq!(send(r#"{"config":{"theme":"dark"}}"#), 200);
    assert_eq!(send(r#"{"config":"dark"}"#), 400);
    let large = json!({ "config": { "theme": "x".repeat(100_000) } });
    assert_eq!(send(&large.to_string()), 413);
    let get = |path: &str| putemu.read(path).1;
    assert_eq!(get("/v2/config")["config"], json!({ "theme": "dark" }));
    assert_eq!(get("/v2/config/theme")["value"], "dark");
    putemu.read("/v2/config?ids=99");
    let log = putemu.log(&[]);
    assert_eq!(log.last().unwrap()["unknown_options"], json!(["ids"]));
}
