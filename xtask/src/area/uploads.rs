use serde_json::json;

use super::VIDEO;
use super::trash::is_code;
use crate::compare::{Known, Questions};
use crate::fixture::{MISSING, SCRATCH};
use crate::guard::Allowed;
use crate::side::Result;

pub const ALLOWED: &[Allowed] = &[];

const EXPOSED: &str = "headers access-control-expose-headers";
const EXPOSED_REASON: &str = "put.io names other headers there, and no web page sends this form";
const LATER: &str = "body file content_type";
const LATER_REASON: &str = "put.io learns the type of a subtitle after its reply";

pub const KNOWN: &[Known] = &[
    ("upload a subtitle", &[EXPOSED], EXPOSED_REASON),
    ("upload a subtitle", &[LATER], LATER_REASON),
    ("upload a text", &[EXPOSED], EXPOSED_REASON),
    ("upload an unknown type", &[EXPOSED], EXPOSED_REASON),
    ("upload without an extension", &[EXPOSED], EXPOSED_REASON),
    ("upload to a taken name", &[EXPOSED], EXPOSED_REASON),
    ("upload to a taken name", &[LATER], LATER_REASON),
    ("upload into a missing folder", &[EXPOSED], EXPOSED_REASON),
    ("upload into a file", &[EXPOSED], EXPOSED_REASON),
];

/// Each file has the content of a sample, so a run that stops leaves nothing strange.
pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
    let (video, missing) = (side.id(VIDEO)?, side.id(MISSING)?);
    let root = side.root.ok_or("there is no folder to work in")?;
    let scratch = ask.create("create a folder for uploads", root, SCRATCH)?;
    for (question, folder, name) in [
        ("upload a subtitle", scratch, "new.srt"),
        ("upload a text", scratch, "new.txt"),
        ("upload an unknown type", scratch, "new.putemu"),
        ("upload without an extension", scratch, "new"),
        ("upload into a missing folder", missing, "new.srt"),
        ("upload into a file", video, "new.srt"),
    ] {
        ask.upload(question, folder, name, |_| {})?;
    }
    ask.upload("upload to a taken name", scratch, "new.srt", |sent| {
        let name = &mut sent["body"]["file"]["name"];
        let code = name.as_str().and_then(|name| name.strip_prefix("new "));
        let code = code.and_then(|name| name.strip_suffix(".srt"));
        if code.is_some_and(is_code) {
            *name = json!("new <code>.srt");
        }
    })?;
    ask.post(
        "delete the uploads",
        "/v2/files/delete?skip_trash=true",
        &format!("file_ids={scratch}"),
    )?;
    Ok(())
}
