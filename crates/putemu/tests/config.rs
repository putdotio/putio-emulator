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
    let get = |path: &str| putemu.get(&format!("{path}?oauth_token=putemu-token")).1;
    assert_eq!(get("/v2/config")["config"], json!({ "theme": "dark" }));
    assert_eq!(get("/v2/config/theme")["value"], "dark");
    let list = get("/v2/config/list");
    assert_eq!(list["configs"][0]["config"], json!({ "theme": "dark" }));
    putemu.get("/v2/config/list?ids=99&oauth_token=putemu-token");
    let log = putemu.log(&[]);
    assert_eq!(log.last().unwrap()["unknown_options"], json!(["ids"]));
}
