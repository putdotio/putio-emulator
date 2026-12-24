use serde_json::{Value, json};

use crate::compare::{Known, Questions, types};
use crate::guard::{Allowed, Effect};
use crate::side::Result;

pub const ALLOWED: &[Allowed] = &[("GET", "/v2/events/list", Effect::Reads)];

pub const KNOWN: &[Known] = &[];

/// The events of the account are its own. This keeps the shape of the kind
/// that `putemu` has.
fn own_kind(found: &mut Value) {
    let body = &mut found["body"];
    if let Some(events) = body["events"].as_array_mut() {
        events.retain(|event| event["type"] == "transfer_completed");
        // The file of an old event can be gone.
        for event in events {
            event["file_id"] = json!("not compared");
        }
    }
    *body = types(body);
}

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    ask.part("history", "/v2/events/list?per_page=1000", own_kind)?;
    ask.part(
        "history before the start",
        "/v2/events/list?before=1",
        own_kind,
    )?;
    ask.part("history without a size", "/v2/events/list", |found| {
        found["body"]["events"] = types(&found["body"]["events"][0]["id"]);
        found["body"] = types(&found["body"]);
    })
}
