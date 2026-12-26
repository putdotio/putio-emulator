mod common;

use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

use common::{DEADLINE, Putemu};
use serde_json::{Value, json};

/// The live updates of one client, read like SockJS reads them.
struct Client {
    session: String,
    lines: std::io::Lines<BufReader<ureq::BodyReader<'static>>>,
}

impl Client {
    fn open(putemu: &Putemu, session: &str) -> Self {
        let session = format!("{}/socket/sockjs/000/{session}", putemu.url);
        let agent = ureq::Agent::config_builder()
            .timeout_recv_body(Some(DEADLINE))
            .build()
            .new_agent();
        let reply = agent.post(format!("{session}/xhr_streaming?t=1"));
        let reply = reply.send_empty().unwrap();
        let mut lines = BufReader::new(reply.into_body().into_reader()).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "h".repeat(2048));
        Self { session, lines }
    }

    fn signed_in(putemu: &Putemu, session: &str) -> Self {
        let mut client = Self::open(putemu, session);
        assert_eq!(client.line(), "o");
        assert_eq!(client.send(&json!(["putemu-push-token"])), 204);
        client
    }

    fn send(&self, messages: &Value) -> u16 {
        let request = ureq::post(format!("{}/xhr_send?t=1", self.session));
        let request = request.config().http_status_as_error(false).build();
        let request = request.header("content-type", "text/plain");
        request
            .send(messages.to_string())
            .unwrap()
            .status()
            .as_u16()
    }

    /// The next line that is not a heartbeat, or nothing when the reply ended.
    fn next(&mut self) -> Option<String> {
        self.lines
            .by_ref()
            .map_while(Result::ok)
            .find(|line| line != "h")
    }

    fn line(&mut self) -> String {
        self.next().expect("the updates ended")
    }

    /// Reads until this update comes.
    fn wait_for(&mut self, name: &str) -> Value {
        let start = Instant::now();
        while start.elapsed() < DEADLINE {
            let line = self.line();
            let texts: Vec<String> = serde_json::from_str(line.strip_prefix('a').unwrap()).unwrap();
            for text in texts {
                let update: Value = serde_json::from_str(&text).unwrap();
                if update["type"] == name {
                    return update["value"].clone();
                }
            }
        }
        panic!("no {name}");
    }
}

#[test]
fn says_that_there_is_no_web_socket() {
    let putemu = Putemu::start(&[]);
    let (status, info) = putemu.get("/socket/sockjs/info?t=1");
    assert_eq!((status, &info["websocket"]), (200, &json!(false)));
}

#[test]
fn hears_how_the_clock_moves_a_transfer() {
    let putemu = Putemu::start(&[]);
    putemu.at("10:00:00");
    let mut client = Client::signed_in(&putemu, "one");
    let url = "https://example.com/Tide.mkv";
    let added = putemu.post("/v2/transfers/add", &json!({ "url": url })).1;
    let created = client.wait_for("transfer_create");
    assert_eq!(created, added["transfer"]);
    let id = &added["transfer"]["id"];
    putemu.post(
        "/v2/transfers/cancel",
        &json!({ "transfer_ids": id.to_string() }),
    );
    assert_eq!(client.wait_for("transfers_count"), 0);
    putemu.post("/v2/transfers/add", &json!({ "url": url }));
    let created = client.wait_for("transfer_create");
    putemu.at("10:00:07");
    assert_eq!(client.wait_for("transfer_update")["percent_done"], 50);
    putemu.at("10:01:00");
    let file = client.wait_for("file_create");
    assert_eq!(file["name"], "Tide.mkv");
    let icon = file["icon"].as_str().unwrap();
    assert!(icon.starts_with(&putemu.url), "{icon}");

    let id = &file["id"];
    putemu.post(&format!("/v2/files/{id}/mp4"), &json!({}));
    let queued = json!({ "id": id, "status": "IN_QUEUE" });
    assert_eq!(client.wait_for("mp4_update"), queued);
    putemu.at("10:02:00");
    assert_eq!(client.wait_for("mp4_update")["status"], "COMPLETED");
    putemu.post("/v2/transfers/clean", &json!({}));
    assert_eq!(client.wait_for("transfer_delete")["id"], created["id"]);
}

#[test]
fn hears_what_other_clients_do_to_files() {
    let putemu = Putemu::start(&[]);
    let mut client = Client::signed_in(&putemu, "one");
    let name = json!({ "file_id": 1001, "name": "New.mp4" });
    putemu.post("/v2/files/rename", &name);
    let updated = client.wait_for("file_update");
    assert_eq!(
        (&updated["id"], &updated["name"]),
        (&json!(1001), &json!("New.mp4"))
    );
    let place = json!({ "file_ids": "1001", "parent_id": 102 });
    putemu.post("/v2/files/move", &place);
    let moved = client.wait_for("file_move");
    assert_eq!(
        json!([moved["id"], moved["old_parent_id"], moved["parent_id"]]),
        json!([1001, 101, 102])
    );
    putemu.post("/v2/files/delete", &json!({ "file_ids": "1001" }));
    assert_eq!(client.wait_for("file_delete")["id"], 1001);
}

#[test]
fn a_client_that_comes_back_hears_what_it_missed() {
    let putemu = Putemu::start(&[]);
    let mut old = Client::signed_in(&putemu, "one");
    let mut new = Client::open(&putemu, "one");
    assert!(old.line().starts_with("c[2010,"));
    assert_eq!(old.next(), None);
    drop(new);
    putemu.post("/v2/files/delete", &json!({ "file_ids": "1001" }));
    new = Client::open(&putemu, "one");
    assert_eq!(new.wait_for("file_delete")["id"], 1001);
}

#[test]
fn refuses_a_wrong_token_and_other_messages() {
    let putemu = Putemu::start(&[]);
    let mut wrong = Client::open(&putemu, "one");
    assert_eq!(wrong.line(), "o");
    assert_eq!(wrong.send(&json!(["nope"])), 204);
    assert_eq!(wrong.send(&json!(["putemu-push-token"])), 404);
    assert_eq!(wrong.line(), "c[4001,\"Unauthorized\"]");
    assert_eq!(wrong.next(), None);
    assert_eq!(wrong.send(&json!(["putemu-push-token"])), 404);

    let client = Client::signed_in(&putemu, "two");
    assert_eq!(client.send(&json!(["{\"type\":\"custom\"}"])), 501);
}

#[test]
fn a_reset_and_faults_end_updates() {
    let putemu = Putemu::start(&[]);
    let mut client = Client::signed_in(&putemu, "one");
    putemu.control("POST", "reset", &Value::Null);
    assert_eq!(client.next(), None);
    assert_eq!(client.send(&json!(["putemu-push-token"])), 404);

    let fault = json!({ "operation": "updates.open", "effect": { "cut_after": 2051 }, "times": 1 });
    putemu.fault(&fault);
    let mut cut = Client::signed_in(&putemu, "two");
    assert_eq!(cut.next(), None);

    let fault = json!({ "operation": "updates.open", "effect": { "stall_after": 2051 } });
    putemu.fault(&fault);
    let mut stalled = Client::signed_in(&putemu, "three");
    putemu.post("/v2/files/delete", &json!({ "file_ids": "1001" }));
    let start = Instant::now();
    assert_eq!(stalled.next(), None);
    assert!(start.elapsed() > Duration::from_secs(2));
}

#[test]
fn a_fault_on_a_byte_that_never_comes_does_not_count() {
    let putemu = Putemu::start(&[]);
    let effect = json!({ "change_byte": 1_000_000 });
    putemu.fault(&json!({ "operation": "updates.open", "effect": effect, "times": 1 }));
    drop(Client::signed_in(&putemu, "one"));
    let faults = putemu.control("GET", "fault", &Value::Null).1["faults"].clone();
    assert_eq!(
        (&faults[0]["times"], &faults[0]["acted"]),
        (&json!(1), &json!(0))
    );
}

#[test]
fn closing_a_world_ends_its_updates() {
    let putemu = Putemu::start(&[]);
    let world = putemu.world(&json!({}));
    let mut client = Client::signed_in(&world, "one");
    assert_eq!(world.control("POST", "close", &Value::Null).0, 200);
    assert_eq!(client.next(), None);
}

#[test]
fn a_quiet_connection_beats() {
    let putemu = Putemu::start(&[]);
    let mut client = Client::signed_in(&putemu, "one");
    let start = Instant::now();
    assert_eq!(client.lines.next().unwrap().unwrap(), "h");
    let quiet = start.elapsed();
    assert!(quiet < Duration::from_secs(12), "{quiet:?}");
}
