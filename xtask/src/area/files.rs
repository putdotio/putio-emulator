use serde_json::{Value, json};

use super::{EPISODE, FILMS, SUBTITLE, VIDEO};
use crate::compare::{FLAG_VALUES, Known, LONG_TEXT, OWN_WORDS, Questions, types};
use crate::fixture::MISSING;
use crate::guard::{Allowed, Effect};
use crate::side::{Body, Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/files/list", Effect::Reads),
    ("OPTIONS", "/v2/files/list", Effect::Reads),
    ("POST", "/v2/files/list/continue", Effect::Reads),
    ("GET", "/v2/files/list/items-shared-with-you", Effect::Reads),
    ("GET", "/v2/files/{}/next-file", Effect::Reads),
    ("GET", "/v2/files/{}", Effect::Reads),
    ("GET", "/v2/files/search", Effect::Reads),
    ("POST", "/v2/files/search/continue", Effect::Reads),
];

const LIST_FLAGS: [&str; 16] = [
    "breadcrumbs",
    "codecs_parent",
    "hidden",
    "media_info_parent",
    "media_metadata",
    "media_metadata_parent",
    "mp4_status",
    "mp4_status_parent",
    "mp4_stream_url",
    "mp4_stream_url_parent",
    "no_cursor",
    "stream_url",
    "stream_url_parent",
    "total",
    "video_metadata",
    "video_metadata_parent",
];
const DETAILS_FLAGS: [&str; 8] = [
    "codecs",
    "media_info",
    "media_metadata",
    "mp4_status",
    "mp4_stream_url",
    "start_from",
    "stream_url",
    "video_metadata",
];

const SHARED: &str = "shared with you";
const LAST_VIDEO: &str = "next video after the last one";

pub const KNOWN: &[Known] = &[
    ("list only NOPE", OWN_WORDS.0, OWN_WORDS.1),
    ("search for a long text", OWN_WORDS.0, OWN_WORDS.1),
    ("shared with you, only NOPE", OWN_WORDS.0, OWN_WORDS.1),
    (
        SHARED,
        &["body files", "body total"],
        "the test account has a friend who shares files, the sample account does not",
    ),
    (
        LAST_VIDEO,
        &[
            "status",
            "body status",
            "body next_file",
            "body error_id",
            "body error_message",
            "body error_type",
            "body error_uri",
            "body extra",
            "body status_code",
        ],
        "put.io can suggest a video from another folder",
    ),
];

fn all_flags(names: &[&str], value: &str) -> String {
    let pairs: Vec<_> = names.iter().map(|name| format!("{name}={value}")).collect();
    pairs.join("&")
}

fn encoded(cursor: &str) -> String {
    cursor
        .replace('%', "%25")
        .replace('=', "%3D")
        .replace('+', "%2B")
        .replace('&', "%26")
}

/// The account has other files too. This leaves only the samples, which have a
/// name instead of a number by now.
fn own_files(found: &mut Value) {
    let body = &mut found["body"];
    if let Some(files) = body["files"].as_array_mut() {
        files.retain(|file| file["id"].is_string());
    }
    body["total"] = types(&body["total"]);
}

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
    let missing = side.id(MISSING)?;
    let (films, video, subtitle, episode) = (
        side.id(FILMS)?,
        side.id(VIDEO)?,
        side.id(SUBTITLE)?,
        side.id(EPISODE)?,
    );
    let file = |id: u64, rest: &str| format!("/v2/files/{id}/{rest}");

    // Both sides must have opened these two before the lists show when.
    let content = side.send(
        "GET",
        &format!("/v2/files/{video}/stream"),
        Token::Download,
        &[],
        Body::None,
    )?;
    let link = content
        .headers
        .get("location")
        .ok_or("stream did not redirect")?;
    side.send("GET", link, Token::None, &[], Body::None)?;
    side.get(&format!("/v2/files/{episode}/hls/media.m3u8"))?;

    ask.send(
        "list with the download token",
        "GET",
        "/v2/files/list",
        Token::Download,
        &[],
    )?;

    for name in ["list the root", "list the root + parent_id"] {
        let path = if name.ends_with("parent_id") {
            "/v2/files/list?parent_id=0"
        } else {
            "/v2/files/list"
        };
        ask.part(name, path, |root| {
            root["body"] = json!({ "parent": types(&root["body"]["parent"]), "keys":
                root["body"].as_object().map(|body| body.keys().cloned().collect::<Vec<_>>()) });
        })?;
    }
    for (name, parent) in [
        ("a folder", films),
        ("a video", video),
        ("a text file", subtitle),
    ] {
        let path = format!("/v2/files/list?parent_id={parent}");
        ask.get(&format!("list {name}"), &path)?;
        for option in LIST_FLAGS {
            let query = format!("{option}=1");
            ask.get(
                &format!("list {name} + {query}"),
                &format!("{path}&{query}"),
            )?;
        }
        for value in FLAG_VALUES {
            let query = all_flags(&LIST_FLAGS, value);
            let question = format!("list {name} + every flag {value}");
            ask.get(&question, &format!("{path}&{query}"))?;
        }

        let path = format!("/v2/files/{parent}");
        ask.get(&format!("details of {name}"), &path)?;
        for option in DETAILS_FLAGS {
            let query = format!("{option}=1");
            ask.get(
                &format!("details of {name} + {query}"),
                &format!("{path}?{query}"),
            )?;
        }
        for value in FLAG_VALUES {
            let query = all_flags(&DETAILS_FLAGS, value);
            let question = format!("details of {name} + every flag {value}");
            ask.get(&question, &format!("{path}?{query}"))?;
        }
    }
    let shared = "/v2/files/list/items-shared-with-you";
    let shape = |list: &mut Value| list["body"]["parent"] = types(&list["body"]["parent"]);
    ask.part(SHARED, shared, shape)?;
    ask.part(SHARED, "/v2/files/list?parent_id=-2", shape)?;
    for list in [
        format!("{shared}?"),
        "/v2/files/list?parent_id=-2&".to_owned(),
    ] {
        let path = format!("{list}file_type=NOPE");
        ask.get("shared with you, only NOPE", &path)?;
    }
    for value in FLAG_VALUES {
        let path = format!("{shared}?{}", all_flags(&LIST_FLAGS, value));
        ask.part(SHARED, &path, shape)?;
    }
    for value in FLAG_VALUES {
        ask.get(
            &format!("one page with no_cursor={value}"),
            &format!("/v2/files/list?parent_id={films}&per_page=1&no_cursor={value}"),
        )?;
    }
    for content_type in ["video/mp4", "video", "nope"] {
        ask.get(
            &format!("list only content {content_type}"),
            &format!("/v2/files/list?parent_id={films}&content_type={content_type}"),
        )?;
    }
    ask.get("details of a missing file", &format!("/v2/files/{missing}"))?;
    ask.part("details of the root", "/v2/files/0", |root| {
        root["body"] = types(&root["body"]);
    })?;
    for file_type in ["VIDEO", "TEXT", "FOLDER", "VIDEO,TEXT", "NOPE"] {
        ask.get(
            &format!("list only {file_type}"),
            &format!("/v2/files/list?parent_id={films}&file_type={file_type}"),
        )?;
    }

    ask.part(
        "search without a page size",
        "/v2/files/search?query=northbound",
        own_files,
    )?;
    for query in [
        "northbound",
        "Low+Tide",
        "episode",
        "tide+1",
        "1+tide",
        "srt",
        "north",
        "bound",
    ] {
        let path = format!("/v2/files/search?query={query}&per_page=1000");
        ask.part(&format!("search {query}"), &path, own_files)?;
    }
    for option in ["type", "file_type"] {
        for kind in ["VIDEO", "TEXT,PDF"] {
            let path = format!("/v2/files/search?query=northbound&per_page=1000&{option}={kind}");
            ask.part(&format!("search + {option}={kind}"), &path, own_files)?;
        }
    }
    for (name, path) in [
        ("search for nothing", "/v2/files/search?query=&per_page=1"),
        ("search without a query", "/v2/files/search?per_page=1"),
    ] {
        ask.part(name, path, |found| {
            let names = found["body"].as_object().map(|body| body.keys().cloned());
            found["body"] = json!(names.map(Iterator::collect::<Vec<_>>));
        })?;
    }
    let long = "x".repeat(LONG_TEXT);
    ask.get(
        "search for a long text",
        &format!("/v2/files/search?query={long}"),
    )?;
    let first = side.json("/v2/files/search?query=tide&per_page=1")?;
    let cursor = first["cursor"].as_str().ok_or("search has no cursor")?;
    let form = format!("cursor={}", encoded(cursor));
    for (name, query, form) in [
        ("", "", form.clone()),
        (" + per_page", "?per_page=1", form.clone()),
        (" + per_page in the form", "", format!("{form}&per_page=1")),
    ] {
        ask.post_part(
            &format!("second page of a search{name}"),
            &format!("/v2/files/search/continue{query}"),
            &form,
            |page| {
                let files = page["body"]["files"].as_array().map(Vec::len);
                page["body"] = json!({ "total": types(&page["body"]["total"]), "files": files });
            },
        )?;
    }
    ask.post(
        "a wrong search cursor",
        "/v2/files/search/continue",
        "cursor=zzz",
    )?;
    ask.get(
        "list a missing folder",
        &format!("/v2/files/list?parent_id={missing}"),
    )?;

    let mut page = ask.get(
        "first page",
        &format!("/v2/files/list?parent_id={films}&per_page=1"),
    )?;
    let body = page.json()?;
    let cursor = body["cursor"].as_str().ok_or("the list has no cursor")?;
    ask.post(
        "page 2 + per_page in the form",
        "/v2/files/list/continue",
        &format!("cursor={}&per_page=1", encoded(cursor)),
    )?;
    let mut number = 1;
    while let Some(cursor) = page.json()?["cursor"].as_str() {
        number += 1;
        let form = format!("cursor={}", encoded(cursor));
        page = ask.post(
            &format!("page {number}"),
            "/v2/files/list/continue?per_page=1",
            &form,
        )?;
    }
    ask.post("a wrong cursor", "/v2/files/list/continue", "cursor=zzz")?;

    ask.get("next video", &file(episode, "next-file?file_type=VIDEO"))?;
    let last = side.id("Shows/Low Tide/Low Tide – Episode 2.mp4")?;
    ask.get(LAST_VIDEO, &file(last, "next-file?file_type=VIDEO"))?;
    ask.get("next file without a type", &file(episode, "next-file"))?;
    ask.get(
        "missing file: next-file?file_type=VIDEO",
        &file(missing, "next-file?file_type=VIDEO"),
    )?;

    let headers = [
        ("access-control-request-method", "POST"),
        ("access-control-request-headers", "content-type"),
    ];
    let preflight = side.send(
        "OPTIONS",
        "/v2/files/list",
        Token::None,
        &headers,
        Body::None,
    )?;
    let allowed: Vec<_> = [
        "allow-origin",
        "allow-credentials",
        "allow-headers",
        "allow-methods",
        "max-age",
    ]
    .iter()
    .map(|name| {
        preflight
            .headers
            .get(&format!("access-control-{name}"))
            .cloned()
    })
    .collect();
    let preflight = json!({ "status": preflight.status, "headers": allowed });
    ask.answers
        .push(("browser preflight".to_owned(), preflight));
    Ok(())
}
