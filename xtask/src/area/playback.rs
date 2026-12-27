use super::{EPISODE, FILMS, SHOWS, SUBTITLE, VIDEO};
use crate::compare::{FLAG_VALUES, Known, Questions};
use crate::fixture::MISSING;
use crate::guard::{Allowed, Effect, Place};
use crate::side::{Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/files/{}/subtitles", Effect::Reads),
    ("GET", "/v2/files/{}/subtitles/{}", Effect::Reads),
    ("GET", "/v2/files/{}/start-from", Effect::Reads),
    (
        "POST",
        "/v2/files/{}/start-from/set",
        Effect::Changes(&[Place::Below("{}")]),
    ),
    (
        "GET",
        "/v2/files/{}/start-from/delete",
        Effect::Changes(&[Place::Below("{}")]),
    ),
    (
        "POST",
        "/v2/files/{}/start-from",
        Effect::Changes(&[Place::Below("{}")]),
    ),
    (
        "POST",
        "/v2/files/{}/start-from/delete",
        Effect::Changes(&[Place::Below("{}")]),
    ),
    ("GET", "/v2/files/{}/url", Effect::Reads),
    ("GET", "/v2/files/{}/download", Effect::Reads),
    ("GET", "/v2/files/{}/xspf", Effect::Reads),
    ("GET", "/v2/files/{}/mp4", Effect::Reads),
    ("GET", "/v2/files/{}/mp4/stream", Effect::Reads),
    ("GET", "/v2/files/{}/stream", Effect::Reads),
    ("GET", "/v2/files/{}/hls/media.m3u8", Effect::Reads),
    ("GET", "/hls/playlist/{}/{}", Effect::Reads),
    ("GET", "/hls/stream-new/{}/{}", Effect::Reads),
    ("GET", "/hls/stream/{}/{}", Effect::Reads),
    ("GET", "/download/{}", Effect::Reads),
    ("GET", "/stream/{}", Effect::Reads),
    ("HEAD", "/stream/{}", Effect::Reads),
];

const DOWNLOADED: &str = "downloaded video";
const NO_TOKEN: &str = "HLS video playlist without a token";

pub const KNOWN: &[Known] = &[
    (
        "VLC playlist of a folder",
        &["headers content-disposition"],
        "put.io names this playlist in a way that no client shows",
    ),
    (
        "VLC playlist of a folder of folders",
        &["body error_message", "body error_type"],
        "no client and no document names this error",
    ),
    (
        DOWNLOADED,
        &["headers content-disposition"],
        "put.io makes the browser save the file, putemu shows it",
    ),
    (
        NO_TOKEN,
        &[
            "body",
            "headers access-control-allow-credentials",
            "headers access-control-allow-origin",
            "headers access-control-expose-headers",
            "headers content-type",
        ],
        "put.io sends a web page here",
    ),
];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
    let (films, video, subtitle, episode) = (
        side.id(FILMS)?,
        side.id(VIDEO)?,
        side.id(SUBTITLE)?,
        side.id(EPISODE)?,
    );
    let missing = side.id(MISSING)?;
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
    ask.send(
        "stream with the account token",
        "GET",
        &file(video, "stream"),
        Token::Account,
        &[],
    )?;
    for (name, token) in [("a wrong", Token::Is("nope")), ("no", Token::None)] {
        ask.send(
            &format!("stream with {name} token"),
            "GET",
            &file(video, "stream"),
            token,
            &[],
        )?;
    }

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
    ask.post("save the position", &file(video, "start-from"), "time=42")?;
    ask.get("position after save", &file(video, "start-from"))?;
    ask.post(
        "clear the position with a post",
        &file(video, "start-from/delete"),
        "",
    )?;
    ask.get("position after that", &file(video, "start-from"))?;
    ask.get("position of a folder", &file(films, "start-from"))?;
    ask.get("position of a text file", &file(subtitle, "start-from"))?;

    for (name, id) in [
        ("a video", video),
        ("a folder", films),
        ("a missing file", missing),
    ] {
        ask.get(&format!("storage address of {name}"), &file(id, "url"))?;
        let question = format!("download of {name}");
        ask.send(
            &question,
            "GET",
            &file(id, "download"),
            Token::Download,
            &[],
        )?;
    }
    for (name, id) in [
        ("a video", video),
        ("a folder", films),
        ("a folder of folders", side.id(SHOWS)?),
        ("a folder of videos", side.id("Shows/Low Tide")?),
        ("a subtitle", subtitle),
        ("a missing file", missing),
    ] {
        let question = format!("VLC playlist of {name}");
        ask.send(&question, "GET", &file(id, "xspf"), Token::Download, &[])?;
    }
    let direct = side.json(&file(video, "url"))?["url"].take();
    let direct = direct.as_str().ok_or("no storage address")?;
    ask.send(DOWNLOADED, "GET", direct, Token::None, &[])?;
    for languages in ["eng", "fre", "nope", ""] {
        ask.get(
            &format!("subtitles + languages={languages}"),
            &format!("{path}?languages={languages}"),
        )?;
        ask.send(
            &format!("HLS + subtitle_languages={languages}"),
            "GET",
            &file(
                video,
                &format!("hls/media.m3u8?subtitle_languages={languages}"),
            ),
            Token::Download,
            &[],
        )?;
    }
    ask.get("conversion", &file(video, "mp4"))?;
    ask.get("conversion of a folder", &file(films, "mp4"))?;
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
        "start-from",
        "mp4",
        "stream",
        "hls/media.m3u8",
        "mp4/stream",
    ] {
        ask.get(&format!("missing file: {rest}"), &file(missing, rest))?;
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
    for query in FLAG_VALUES
        .map(|value| format!("original={value}"))
        .into_iter()
        .chain(["max_subtitle_count=-1", "subtitle_key=all"].map(str::to_owned))
    {
        let path = format!("{hls}?{query}");
        ask.send(
            &format!("HLS + {query}"),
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
    Ok(())
}
