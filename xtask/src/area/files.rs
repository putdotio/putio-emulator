use serde_json::json;

use super::{EPISODE, FILMS, SUBTITLE, VIDEO};
use crate::compare::{FLAG_VALUES, Known, Questions, types};
use crate::guard::{Allowed, Effect};
use crate::side::{Body, Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/files/list", Effect::Reads),
    ("OPTIONS", "/v2/files/list", Effect::Reads),
    ("POST", "/v2/files/list/continue", Effect::Reads),
    ("GET", "/v2/files/{}/next-file", Effect::Reads),
];

const LAST_VIDEO: &str = "next video after the last one";

pub const KNOWN: &[Known] = &[(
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
)];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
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
        for option in [
            "breadcrumbs",
            "media_info_parent",
            "mp4_status_parent",
            "mp4_stream_url_parent",
            "stream_url_parent",
            "video_metadata_parent",
        ] {
            let values = if parent == video {
                &FLAG_VALUES[..]
            } else {
                &FLAG_VALUES[..1]
            };
            for value in values {
                ask.get(
                    &format!("list {name} + {option}={value}"),
                    &format!("{path}&{option}={value}"),
                )?;
            }
        }
    }
    ask.get("list a missing folder", "/v2/files/list?parent_id=1")?;

    let mut page = ask.get(
        "first page",
        &format!("/v2/files/list?parent_id={films}&per_page=1"),
    )?;
    let mut number = 1;
    while let Some(cursor) = page.json()?["cursor"].as_str() {
        number += 1;
        let form = format!("cursor={}", cursor.replace('=', "%3D").replace('+', "%2B"));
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
        &file(1, "next-file?file_type=VIDEO"),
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
