use std::time::Duration;

use serde_json::{Value, json};

use crate::compare::{FLAG_VALUES, Known, OWN_WORDS, Questions, types};
use crate::fixture::SCRATCH;
use crate::guard::{Allowed, Effect, Place};
use crate::side::Result;

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/trash/list", Effect::Reads),
    ("POST", "/v2/trash/list/continue", Effect::Reads),
    (
        "POST",
        "/v2/trash/restore",
        Effect::Changes(&[Place::Trashed("file_ids")]),
    ),
    (
        "POST",
        "/v2/trash/delete",
        Effect::Changes(&[Place::Trashed("file_ids")]),
    ),
];

pub const KNOWN: &[Known] = &[
    ("restore what is gone", OWN_WORDS.0, OWN_WORDS.1),
    ("delete what is gone", OWN_WORDS.0, OWN_WORDS.1),
    (
        "delete from the trash after skip_trash=1",
        OWN_WORDS.0,
        OWN_WORDS.1,
    ),
    (
        "delete from the trash after skip_trash=true",
        OWN_WORDS.0,
        OWN_WORDS.1,
    ),
    (
        "delete from the trash after skip_trash=True",
        OWN_WORDS.0,
        OWN_WORDS.1,
    ),
    (
        "delete from the trash after skip_trash=yes",
        OWN_WORDS.0,
        OWN_WORDS.1,
    ),
];

/// Other files can be in the trash. This leaves only what the questions put
/// there, which has a name instead of a number by now.
fn own_entries(found: &mut Value) {
    let body = &mut found["body"];
    if let Some(files) = body["files"].as_array_mut() {
        files.retain(|file| file["id"].is_string());
    }
    for name in ["cursor", "total", "trash_size"] {
        if !body[name].is_null() {
            body[name] = types(&body[name]);
        }
    }
}

/// put.io makes a taken name different with eight letters and digits.
pub fn is_code(text: &str) -> bool {
    text.len() == 8 && text.chars().all(|sign| sign.is_ascii_alphanumeric())
}

/// put.io can finish a restore after its reply.
fn wait_for(ask: &Questions<'_>, file: u64) -> Result<()> {
    for _ in 0..40 {
        if ask.side.get(&format!("/v2/files/{file}"))?.status == 200 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("a restored file did not come back".into())
}

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let root = ask.side.root.ok_or("there is no folder to work in")?;
    let scratch = ask.create("create a folder to delete from", root, SCRATCH)?;
    let one = ask.create("create One", scratch, "Scratch/One")?;
    let below = ask.create("create Below", one, "Scratch/One/Below")?;
    let list = "/v2/trash/list?per_page=1000";
    let details = |id: u64| format!("/v2/files/{id}");
    let ids = |id: u64| format!("file_ids={id}");

    ask.post("move to the trash", "/v2/files/delete", &ids(one))?;
    ask.part("trash", list, own_entries)?;
    ask.get("details of a file in the trash", &details(one))?;
    ask.get(
        "list a folder in the trash",
        &format!("/v2/files/list?parent_id={one}"),
    )?;
    ask.post("restore", "/v2/trash/restore", &ids(one))?;
    wait_for(ask, below)?;
    ask.part("trash after a restore", list, own_entries)?;
    ask.get("details of a restored folder", &details(one))?;
    ask.get("details of what is below it", &details(below))?;

    ask.post("move One away", "/v2/files/delete", &ids(one))?;
    let other = ask.create("create another One", scratch, "Scratch/Other")?;
    let form = format!("file_id={other}&name=One");
    ask.post("give it the old name", "/v2/files/rename", &form)?;
    ask.next_second();
    ask.post("restore to a taken name", "/v2/trash/restore", &ids(one))?;
    wait_for(ask, below)?;
    ask.part(
        "list after that restore",
        &format!("/v2/files/list?parent_id={scratch}"),
        |list| {
            for file in list["body"]["files"].as_array_mut().into_iter().flatten() {
                let suffix = file["name"]
                    .as_str()
                    .and_then(|name| name.strip_prefix("One "));
                if suffix.is_some_and(is_code) {
                    file["name"] = json!("One <code>");
                }
            }
        },
    )?;
    let form = format!("file_ids={other}");
    ask.post(
        "delete the other One",
        "/v2/files/delete?skip_trash=true",
        &form,
    )?;

    ask.post("move to the trash again", "/v2/files/delete", &ids(one))?;
    ask.post("delete from the trash", "/v2/trash/delete", &ids(one))?;
    ask.post("restore what is gone", "/v2/trash/restore", &ids(one))?;
    ask.post("delete what is gone", "/v2/trash/delete", &ids(one))?;

    ask.post("delete a missing file", "/v2/files/delete", &ids(one))?;
    for value in FLAG_VALUES {
        let flags = ["partial_delete", "skip_nonexistents", "skip_owner_check"];
        for flag in flags {
            ask.post(
                &format!("delete a missing file + {flag}={value}"),
                &format!("/v2/files/delete?{flag}={value}"),
                &ids(one),
            )?;
            let two = ask.create(
                &format!("create Two for {flag}={value}"),
                scratch,
                "Scratch/Two",
            )?;
            ask.post(
                &format!("delete + {flag}={value}"),
                &format!("/v2/files/delete?skip_trash=true&{flag}={value}"),
                &ids(two),
            )?;
        }
        let two = ask.create(&format!("create Two for {value}"), scratch, "Scratch/Two")?;
        ask.post(
            &format!("delete + skip_trash={value}"),
            &format!("/v2/files/delete?skip_trash={value}"),
            &ids(two),
        )?;
        ask.post(
            &format!("delete from the trash after skip_trash={value}"),
            "/v2/trash/delete",
            &ids(two),
        )?;
    }
    ask.post(
        "a wrong trash cursor",
        "/v2/trash/list/continue",
        "cursor=zzz",
    )?;
    ask.post(
        "delete the folder at the end",
        "/v2/files/delete?skip_trash=true",
        &ids(scratch),
    )?;
    Ok(())
}
