use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use serde_json::{Value, json};

use crate::fixture;
use crate::putemu::Putemu;
use crate::side::{Answer, Result, Side, Token};

const LIVE: &str = "https://api.put.io";
const VIDEO: &str = "Films/Northbound (2019).mp4";
const SUBTITLE: &str = "Films/Northbound (2019).en.srt";
const EPISODE: &str = "Shows/Low Tide/Low Tide – Episode 1.mp4";

type Snapshots = Vec<(String, Value)>;

/// Differences that stay for now: the question, the exact fields and the reason.
const KNOWN: &[(&str, &[&str], &str)] = &[
    (
        NO_TOKEN,
        &["headers content-type", "body"],
        "put.io sends a web page here",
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
const LAST_VIDEO: &str = "next video after the last one";
const NO_TOKEN: &str = "HLS video playlist without a token";

#[derive(Debug, PartialEq, Eq)]
struct Difference {
    question: String,
    field: String,
    /// How the field differs. It never has a live value.
    what: String,
}

impl fmt::Display for Difference {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {} {}", self.question, self.field, self.what)
    }
}

pub fn live(root: &Path) -> Result<()> {
    let token = std::env::var("PUTIO_TEST_TOKEN")
        .map_err(|_| "set PUTIO_TEST_TOKEN to the token of a test account")?;
    let mut live = Side::new(LIVE, &token)?;
    {
        let source = Putemu::start(root)?;
        fixture::copy(&Side::new(&source.base, &source.token)?, &mut live)?;
    }
    let putemu = Putemu::start(root)?;
    let mut ours = Side::new(&putemu.base, &putemu.token)?;
    fixture::name_files(&mut ours, 0)?;

    let live = journey(&live)?;
    let ours = journey(&ours)?;
    let (known, new): (Vec<_>, Vec<_>) = differences(&live, &ours)
        .into_iter()
        .partition(|difference| reason(difference).is_some());
    for difference in &known {
        println!(
            "known  {difference}: {}",
            reason(difference).unwrap_or_default()
        );
    }
    for difference in &new {
        println!("NEW    {difference}");
    }
    let unchecked = unchecked_operations(&putemu)?;
    for operation in &unchecked {
        println!("NEW    {operation} says it was checked live, but no question covers it");
    }
    println!(
        "{} questions, {} known and {} new differences",
        live.len(),
        known.len(),
        new.len()
    );
    if new.is_empty() && unchecked.is_empty() {
        Ok(())
    } else {
        Err("putemu differs".into())
    }
}

fn reason(difference: &Difference) -> Option<&'static str> {
    KNOWN
        .iter()
        .find(|(question, fields, _)| {
            difference.question == *question && fields.contains(&difference.field.as_str())
        })
        .map(|(_, _, reason)| *reason)
}

fn unchecked_operations(putemu: &Putemu) -> Result<Vec<String>> {
    let asked: BTreeSet<_> = putemu
        .run("log")?
        .iter()
        .filter_map(|entry| entry["operation"].as_str().map(str::to_owned))
        .collect();
    Ok(putemu
        .run("operations")?
        .iter()
        .filter(|operation| operation["evidence"] == "live")
        .filter_map(|operation| operation["name"].as_str().map(str::to_owned))
        .filter(|name| !asked.contains(name))
        .collect())
}

fn differences(live: &Snapshots, ours: &Snapshots) -> Vec<Difference> {
    let mut found = Vec::new();
    for ((question, live), (_, ours)) in live.iter().zip(ours) {
        let mut fields = Vec::new();
        compare("", live, ours, &mut fields);
        found.extend(fields.into_iter().map(|(field, what)| Difference {
            question: question.clone(),
            field,
            what,
        }));
    }
    if live.len() != ours.len() {
        found.push(Difference {
            question: "all questions".to_owned(),
            field: "number".to_owned(),
            what: "is not the same on both sides".to_owned(),
        });
    }
    found
}

fn compare(field: &str, live: &Value, ours: &Value, found: &mut Vec<(String, String)>) {
    let below = |name: &str| format!("{field} {name}").trim_start().to_owned();
    match (live, ours) {
        (Value::Object(live), Value::Object(ours)) => {
            for name in live
                .keys()
                .chain(ours.keys().filter(|name| !live.contains_key(*name)))
            {
                match (live.get(name), ours.get(name)) {
                    (Some(live), Some(ours)) => compare(&below(name), live, ours, found),
                    (Some(_), None) => found.push((below(name), "is missing in putemu".to_owned())),
                    _ => found.push((below(name), "is only in putemu".to_owned())),
                }
            }
        }
        (Value::Array(live), Value::Array(ours)) => {
            if live.len() != ours.len() {
                found.push((
                    field.to_owned(),
                    format!("has {} items, putemu has {}", live.len(), ours.len()),
                ));
            }
            for (index, (live, ours)) in live.iter().zip(ours).enumerate() {
                compare(&below(&index.to_string()), live, ours, found);
            }
        }
        _ if live == ours => {}
        _ if kind(live) == kind(ours) => found.push((
            field.to_owned(),
            format!("has another value, putemu has {ours}"),
        )),
        _ => found.push((
            field.to_owned(),
            format!("is {} live and {} in putemu", kind(live), kind(ours)),
        )),
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// Keeps the names and types of account data, never the data.
fn types(value: &Value) -> Value {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(name, value)| (name.clone(), types(value)))
            .collect(),
        Value::Array(items) => items.first().map_or(json!([]), |item| json!([types(item)])),
        other => json!(kind(other)),
    }
}

struct Questions<'a> {
    side: &'a Side,
    answers: Snapshots,
}

impl Questions<'_> {
    fn add(&mut self, question: &str, answer: &Answer) {
        self.answers
            .push((question.to_owned(), self.side.plain(answer)));
    }

    fn get(&mut self, question: &str, path: &str) -> Result<Answer> {
        let answer = self.side.get(path)?;
        self.add(question, &answer);
        Ok(answer)
    }

    fn send(
        &mut self,
        question: &str,
        method: &str,
        path: &str,
        token: Token<'_>,
        headers: &[(&str, &str)],
    ) -> Result<Answer> {
        let answer = self.side.send(method, path, token, headers, None)?;
        self.add(question, &answer);
        Ok(answer)
    }

    fn post(&mut self, question: &str, path: &str, form: &str) -> Result<Answer> {
        let answer = self.side.post(path, form)?;
        self.add(question, &answer);
        Ok(answer)
    }

    /// For replies with account data: compares the shape of the body.
    fn shape(&mut self, question: &str, path: &str) -> Result<()> {
        let mut plain = self.side.plain(&self.side.get(path)?);
        plain["body"] = types(&plain["body"]);
        self.answers.push((question.to_owned(), plain));
        Ok(())
    }
}

fn journey(side: &Side) -> Result<Snapshots> {
    let mut ask = Questions {
        side,
        answers: Vec::new(),
    };
    let id = |name: &str| side.id(name);
    let (films, video, subtitle, episode) = (id("Films")?, id(VIDEO)?, id(SUBTITLE)?, id(EPISODE)?);
    let file = |id: u64, rest: &str| format!("/v2/files/{id}/{rest}");

    let content = ask.send(
        "stream",
        "GET",
        &file(video, "stream"),
        Token::Download,
        &[],
    )?;
    let link = content
        .headers
        .get("location")
        .ok_or("stream did not redirect")?;
    // Both sides must have opened these two before the lists show when.
    side.send("GET", link, Token::None, &[], None)?;
    side.get(&file(episode, "hls/media.m3u8"))?;
    ask.send(
        "stream with the account token",
        "GET",
        &file(video, "stream"),
        Token::Account,
        &[],
    )?;

    ask.shape("validate", "/v2/oauth2/validate")?;
    for (name, token) in [("a wrong", Token::Is("nope")), ("no", Token::None)] {
        ask.send(
            &format!("validate with {name} token"),
            "GET",
            "/v2/oauth2/validate",
            token,
            &[],
        )?;
        let path = "/v2/account/info";
        ask.send(
            &format!("account with {name} token"),
            "GET",
            path,
            token,
            &[],
        )?;
        ask.send(
            &format!("stream with {name} token"),
            "GET",
            &file(video, "stream"),
            token,
            &[],
        )?;
    }
    ask.send(
        "list with the download token",
        "GET",
        "/v2/files/list",
        Token::Download,
        &[],
    )?;

    ask.shape("account", "/v2/account/info")?;
    ask.shape(
        "account + download_token",
        "/v2/account/info?download_token=1",
    )?;
    ask.shape("account + features", "/v2/account/info?features=1")?;
    ask.shape("settings", "/v2/account/settings")?;
    let mut config = side.plain(&side.get("/v2/config")?);
    let autoplay = types(&config["body"]["config"]["autoplay_next_video"]);
    config["body"]["config"] = json!({ "autoplay_next_video": autoplay });
    ask.answers.push(("config".to_owned(), config));

    for name in ["list the root", "list the root + parent_id"] {
        let path = if name.ends_with("parent_id") {
            "/v2/files/list?parent_id=0"
        } else {
            "/v2/files/list"
        };
        let mut root = side.plain(&side.get(path)?);
        root["body"] = json!({ "parent": types(&root["body"]["parent"]), "keys":
            root["body"].as_object().map(|body| body.keys().cloned().collect::<Vec<_>>()) });
        ask.answers.push((name.to_owned(), root));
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
            ask.get(
                &format!("list {name} + {option}"),
                &format!("{path}&{option}=1"),
            )?;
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

    let path = file(video, "subtitles");
    let tracks = ask.get("subtitles", &path)?.json()?;
    ask.get(
        "subtitles of a video without them",
        &file(episode, "subtitles"),
    )?;
    let track = tracks["subtitles"][0]["url"]
        .as_str()
        .ok_or("no subtitle")?;
    ask.send("subtitle file", "GET", track, Token::None, &[])?;
    ask.send(
        "subtitle file + format",
        "GET",
        &format!("{track}&format=webvtt"),
        Token::None,
        &[],
    )?;
    ask.get("a missing subtitle", &file(video, "subtitles/nope"))?;

    ask.get("next video", &file(episode, "next-file?file_type=VIDEO"))?;
    let last = id("Shows/Low Tide/Low Tide – Episode 2.mp4")?;
    ask.get(LAST_VIDEO, &file(last, "next-file?file_type=VIDEO"))?;
    ask.get("next file without a type", &file(episode, "next-file"))?;

    ask.get("position", &file(video, "start-from"))?;
    ask.post(
        "set the position",
        &file(video, "start-from/set"),
        "time=42",
    )?;
    ask.get("position after set", &file(video, "start-from"))?;
    ask.get(
        "list after set",
        &format!("/v2/files/list?parent_id={films}"),
    )?;
    ask.post(
        "set a position with a fraction",
        &file(video, "start-from/set"),
        "time=30.7",
    )?;
    ask.get("position after a fraction", &file(video, "start-from"))?;
    ask.get("clear the position", &file(video, "start-from/delete"))?;
    ask.get("position after clear", &file(video, "start-from"))?;
    ask.post("set no position", &file(video, "start-from/set"), "")?;
    ask.post(
        "set a negative position",
        &file(video, "start-from/set"),
        "time=-1",
    )?;
    ask.get("position of a folder", &file(films, "start-from"))?;
    ask.get("position of a text file", &file(subtitle, "start-from"))?;

    ask.get("conversion", &file(video, "mp4"))?;
    ask.send(
        "converted video",
        "GET",
        &file(video, "mp4/stream"),
        Token::Download,
        &[],
    )?;
    ask.send(
        "stream of a folder",
        "GET",
        &file(films, "stream"),
        Token::Download,
        &[],
    )?;
    for rest in [
        "subtitles",
        "next-file?file_type=VIDEO",
        "start-from",
        "mp4",
        "stream",
        "hls/media.m3u8",
        "mp4/stream",
    ] {
        ask.get(&format!("missing file: {rest}"), &file(1, rest))?;
    }

    ask.send("video file, headers only", "HEAD", link, Token::None, &[])?;
    ask.send("video file", "GET", link, Token::None, &[])?;
    for range in ["bytes=0-99", "bytes=1000-", "bytes=-500", "bytes=99999999-"] {
        ask.send(
            &format!("video {range}"),
            "GET",
            link,
            Token::None,
            &[("range", range)],
        )?;
    }

    let hls = file(video, "hls/media.m3u8");
    let master = ask.send("HLS", "GET", &hls, Token::Download, &[])?.links();
    for count in [0, 1] {
        let path = format!("{hls}?max_subtitle_count={count}");
        ask.send(
            &format!("HLS + max_subtitle_count {count}"),
            "GET",
            &path,
            Token::Download,
            &[],
        )?;
    }
    ask.send(
        "HLS without subtitles",
        "GET",
        &file(episode, "hls/media.m3u8"),
        Token::Download,
        &[],
    )?;
    ask.send(
        "HLS of a text file",
        "GET",
        &file(subtitle, "hls/media.m3u8"),
        Token::Download,
        &[],
    )?;
    let [video, keyframes, subtitles] = master.as_slice() else {
        return Err("the HLS playlist has other links than expected".into());
    };
    let signed = video
        .split_once('?')
        .map_or(video.as_str(), |(path, _)| path);
    ask.send(NO_TOKEN, "GET", signed, Token::None, &[])?;
    let segments = ask
        .send("HLS video playlist", "GET", video, Token::None, &[])?
        .links();
    ask.send(
        "HLS segment",
        "GET",
        segments.first().ok_or("no segment")?,
        Token::None,
        &[],
    )?;
    ask.send("HLS keyframes", "GET", keyframes, Token::None, &[])?;
    let cues = ask
        .send("HLS subtitle playlist", "GET", subtitles, Token::None, &[])?
        .links();
    ask.send(
        "HLS subtitle",
        "GET",
        cues.first().ok_or("no subtitle segment")?,
        Token::None,
        &[],
    )?;

    let headers = [
        ("access-control-request-method", "POST"),
        ("access-control-request-headers", "content-type"),
    ];
    let preflight = side.send("OPTIONS", "/v2/files/list", Token::None, &headers, None)?;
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
    Ok(ask.answers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshots() -> Snapshots {
        let putemu = Putemu::start(crate::root()).unwrap();
        let mut side = Side::new(&putemu.base, &putemu.token).unwrap();
        fixture::name_files(&mut side, 0).unwrap();
        let answers = journey(&side).unwrap();
        assert_eq!(unchecked_operations(&putemu).unwrap(), Vec::<String>::new());
        answers
    }

    fn answer<'a>(snapshots: &'a mut Snapshots, question: &str) -> &'a mut Value {
        &mut snapshots
            .iter_mut()
            .find(|(name, _)| name == question)
            .unwrap()
            .1
    }

    fn lines(live: &Snapshots, ours: &Snapshots) -> Vec<String> {
        differences(live, ours)
            .iter()
            .map(Difference::to_string)
            .collect()
    }

    #[test]
    fn finds_a_wrong_answer() {
        let good = snapshots();
        assert_eq!(lines(&good, &snapshots()), Vec::<String>::new());

        let mut value = good.clone();
        answer(&mut value, "list a folder")["body"]["files"][0]["file_type"] = json!("FILE");
        assert_eq!(
            lines(&good, &value),
            ["list a folder: body files 0 file_type has another value, putemu has \"FILE\""]
        );

        let mut missing = good.clone();
        let file = &mut answer(&mut missing, "list a folder")["body"]["files"][0];
        file.as_object_mut().unwrap().remove("crc32");
        assert_eq!(
            lines(&good, &missing),
            ["list a folder: body files 0 crc32 is missing in putemu"]
        );

        let mut ignored = good.clone();
        *answer(&mut ignored, "list a video + stream_url_parent") =
            answer(&mut ignored, "list a video").clone();
        assert_eq!(
            lines(&good, &ignored),
            ["list a video + stream_url_parent: body parent stream_url is missing in putemu"]
        );

        let mut order = good.clone();
        let files = &mut answer(&mut order, "list a folder")["body"]["files"];
        files.as_array_mut().unwrap().reverse();
        assert!(!differences(&good, &order).is_empty());
    }

    #[test]
    fn a_known_difference_covers_only_its_own_fields() {
        let ours = snapshots();
        let mut live = ours.clone();
        let last = answer(&mut live, LAST_VIDEO);
        last["status"] = json!(200);
        last["body"] = json!({ "status": "OK", "next_file": {} });
        let found = differences(&live, &ours);
        assert!(!found.is_empty());
        for difference in &found {
            assert!(reason(difference).is_some(), "{difference}");
        }

        let last = answer(&mut live, LAST_VIDEO);
        last["headers"]["content-type"] = json!("text/html");
        last["body"]["more"] = json!(1);
        let new: Vec<_> = differences(&live, &ours)
            .into_iter()
            .filter(|difference| reason(difference).is_none())
            .map(|difference| difference.field)
            .collect();
        assert_eq!(new, ["body more", "headers content-type"]);
    }
}
