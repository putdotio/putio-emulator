use super::{SUBTITLE, VIDEO};
use crate::compare::{FLAG_VALUES, Known, LONG_TEXT, OWN_WORDS, Questions};
use crate::fixture::{CREATE_FOLDER, SCRATCH};
use crate::guard::{Allowed, Effect, Place};
use crate::side::Result;

pub const ALLOWED: &[Allowed] = &[
    (
        "POST",
        "/v2/files/rename",
        Effect::Changes(&[Place::Below("file_id")]),
    ),
    (
        "POST",
        "/v2/files/move",
        Effect::Changes(&[Place::Below("file_ids"), Place::Into("parent_id")]),
    ),
    (
        "POST",
        "/v2/files/watch-status",
        Effect::Changes(&[Place::Below("file_ids")]),
    ),
];

pub const KNOWN: &[Known] = &[
    ("create a folder with no name", OWN_WORDS.0, OWN_WORDS.1),
    (
        "create a folder with a name with a slash",
        OWN_WORDS.0,
        OWN_WORDS.1,
    ),
    ("create a folder with a long name", OWN_WORDS.0, OWN_WORDS.1),
    ("rename to no name", OWN_WORDS.0, OWN_WORDS.1),
    ("rename to a name with a slash", OWN_WORDS.0, OWN_WORDS.1),
    ("rename to a long name", OWN_WORDS.0, OWN_WORDS.1),
    ("watch status with nothing", OWN_WORDS.0, OWN_WORDS.1),
];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
    let (video, subtitle) = (side.id(VIDEO)?, side.id(SUBTITLE)?);
    let films = side.id(super::FILMS)?;
    let list = |id: u64| format!("/v2/files/list?parent_id={id}");

    let root = side.root.ok_or("there is no folder to work in")?;
    let scratch = ask.create("create a folder", root, SCRATCH)?;
    let gone = ask.create("create a folder in it", scratch, "Scratch/Gone")?;
    let shared_with = format!("/v2/files/{gone}/shared-with-v2");
    ask.get("who a new folder is shared with", &shared_with)?;
    let form = format!("file_ids={gone}");
    ask.post("delete for good", "/v2/files/delete?skip_trash=true", &form)?;
    ask.get("who a missing folder is shared with", &shared_with)?;
    ask.get("list after a delete", &list(scratch))?;

    let alpha = ask.create("create Alpha", scratch, "Scratch/Alpha")?;
    let beta = ask.create("create Beta", scratch, "Scratch/Beta")?;
    let long = "x".repeat(LONG_TEXT);
    for (name, value, parent) in [
        ("a name that exists", "Alpha", scratch),
        ("a name in capitals", "ALPHA", scratch),
        ("no name", "", scratch),
        ("a name with a slash", "a%2Fb", scratch),
        ("a long name", long.as_str(), scratch),
        ("a missing parent", "New", gone),
        ("a file as parent", "New", video),
    ] {
        ask.post(
            &format!("create a folder with {name}"),
            CREATE_FOLDER,
            &format!("name={value}&parent_id={parent}"),
        )?;
    }

    for (name, id, value) in [
        ("a folder", alpha, "Gamma"),
        ("to the same name", alpha, "Gamma"),
        ("to a name that exists", alpha, "Beta"),
        ("to no name", alpha, ""),
        ("to a name with a slash", alpha, "a%2Fb"),
        ("to a long name", alpha, long.as_str()),
        ("a missing file", gone, "New"),
    ] {
        ask.post(
            &format!("rename {name}"),
            "/v2/files/rename",
            &format!("file_id={id}&name={value}"),
        )?;
    }
    ask.get("list after renames", &list(scratch))?;

    for (name, ids, parent) in [
        ("a folder", alpha.to_string(), beta),
        ("a folder to where it is", alpha.to_string(), beta),
        ("a missing file", gone.to_string(), beta),
        (
            "a file and a missing one",
            format!("{subtitle},{gone}"),
            scratch,
        ),
        ("a file into a missing folder", alpha.to_string(), gone),
        ("a file into a file", alpha.to_string(), video),
    ] {
        ask.post(
            &format!("move {name}"),
            "/v2/files/move",
            &format!("file_ids={ids}&parent_id={parent}"),
        )?;
    }
    ask.get("list where the folder went", &list(beta))?;
    ask.get("list where the folder was", &list(scratch))?;
    ask.get("details of a moved folder", &format!("/v2/files/{alpha}"))?;
    ask.get(
        "breadcrumbs of a moved folder",
        &format!("{}&breadcrumbs=1", list(alpha)),
    )?;
    let second = ask.create("create a second Gamma", scratch, "Scratch/Gamma")?;
    ask.post(
        "move to a name that exists",
        "/v2/files/move",
        &format!("file_ids={second}&parent_id={beta}"),
    )?;

    ask.next_second();
    ask.create("create a folder with a number", scratch, "Scratch/z10")?;
    ask.next_second();
    ask.create("create a folder with less", scratch, "Scratch/z9")?;
    for sort in ask.values("files.set-sort-by", "sort_by")? {
        ask.post(
            &format!("sort by {sort}"),
            "/v2/files/set-sort-by",
            &format!("file_id={scratch}&sort_by={sort}"),
        )?;
        ask.get(&format!("list sorted by {sort}"), &list(scratch))?;
        ask.get(
            &format!("list + sort_by={sort}"),
            &format!("{}&sort_by={sort}", list(films)),
        )?;
    }
    for (name, id, sort) in [
        ("a file", subtitle, "NAME_ASC"),
        ("a missing folder", gone, "NAME_ASC"),
    ] {
        ask.post(
            &format!("sort {name}"),
            "/v2/files/set-sort-by",
            &format!("file_id={id}&sort_by={sort}"),
        )?;
    }
    ask.post(
        "move the file back",
        "/v2/files/move",
        &format!("file_ids={subtitle}&parent_id={films}"),
    )?;

    for form in FLAG_VALUES
        .map(|value| format!("file_ids={video}&watched={value}"))
        .into_iter()
        .chain([format!("file_ids={video}")])
    {
        let name = form.split_once('&').map_or("nothing", |(_, flag)| flag);
        ask.post(
            &format!("watch status with {name}"),
            "/v2/files/watch-status",
            &form,
        )?;
        ask.get(
            &format!("position after {name}"),
            &format!("/v2/files/{video}/start-from"),
        )?;
    }
    ask.post(
        "save a position to keep",
        &format!("/v2/files/{video}/start-from/set"),
        "time=42",
    )?;
    for (name, watched) in [("watched", "true"), ("unwatched", "")] {
        ask.post(
            &format!("mark a video with a position as {name}"),
            "/v2/files/watch-status",
            &format!("file_ids={video}&watched={watched}"),
        )?;
        ask.get(
            &format!("position of a video that is {name}"),
            &format!("/v2/files/{video}/start-from"),
        )?;
    }
    for (name, id) in [
        ("a folder", films),
        ("a text file", subtitle),
        ("a missing file", gone),
    ] {
        ask.post(
            &format!("watch status of {name}"),
            "/v2/files/watch-status",
            &format!("file_ids={id}&watched=true"),
        )?;
    }
    ask.get("list after a watched folder", &list(films))?;
    ask.post(
        "clear the watch status",
        "/v2/files/watch-status",
        &format!("file_ids={video}&watched="),
    )?;

    ask.post(
        "delete a folder with files",
        "/v2/files/delete?skip_trash=true",
        &format!("file_ids={scratch}"),
    )?;
    ask.get("a file of a deleted folder", &format!("/v2/files/{beta}"))?;
    Ok(())
}
