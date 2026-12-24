use serde_json::Value;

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

/// The account can have transfers, so only the frame of a list is compared.
fn frame(plain: &mut Value) {
    let body = &mut plain["body"];
    body["transfers"] = types(&body["transfers"].is_array().into());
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
        let mp4s = &mut plain["body"]["mp4s"];
        *mp4s = types(&mp4s.is_array().into());
    })?;
    Ok(())
}
