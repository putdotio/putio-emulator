use serde_json::{Value, json};

use crate::compare::{Known, Questions, types};
use crate::guard::{Allowed, Effect};
use crate::side::Result;

/// These only read. A real transfer would download something.
pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/transfers/count", Effect::Reads),
    ("GET", "/v2/transfers/list", Effect::Reads),
    ("GET", "/v2/transfers/{}", Effect::Reads),
    ("GET", "/v2/mp4/queue", Effect::Reads),
];

pub const KNOWN: &[Known] = &[];

/// The account can have items of its own, so only this is compared.
fn is_list(value: &mut Value) {
    *value = json!(value.is_array());
}

fn frame(plain: &mut Value) {
    let body = &mut plain["body"];
    is_list(&mut body["transfers"]);
    if !body["total"].is_null() {
        body["total"] = types(&body["total"]);
    }
}

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    ask.shape("number of transfers", "/v2/transfers/count")?;
    ask.part("transfers", "/v2/transfers/list", frame)?;
    ask.part(
        "a page of transfers",
        "/v2/transfers/list?per_page=1000",
        frame,
    )?;
    ask.get("a missing transfer", "/v2/transfers/1")?;
    ask.part("videos on their way to MP4", "/v2/mp4/queue", |plain| {
        is_list(&mut plain["body"]["mp4s"]);
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_when_a_list_is_missing() {
        let framed = |transfers: Value| {
            let mut plain = json!({ "body": { "transfers": transfers } });
            frame(&mut plain);
            plain
        };
        assert_eq!(framed(json!([])), framed(json!([{ "id": 1 }])));
        assert_ne!(framed(json!([])), framed(Value::Null));
    }
}
