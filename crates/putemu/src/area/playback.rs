use axum::body::Bytes;
use serde_json::{Value, json};

use super::files::{File, Kind, ROOT, any_file, content_file};
use crate::api::{ApiError, Call, Reply, ok};
use crate::media::{self, SubtitleLink};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::{Setup, State};

const PLAYLIST: &str = "application/vnd.apple.mpegurl";

pub const OPERATIONS: &[Operation] = &[
    get(
        "files.subtitles",
        "/v2/files/{id}/subtitles",
        Access::Account,
        &[("languages", OptionKind::Text)],
        Evidence::Live,
        subtitles,
    ),
    get(
        "files.subtitles.download",
        "/v2/files/{id}/subtitles/{key}",
        Access::Subtitle,
        &[("format", OptionKind::OneOf(&["webvtt"]))],
        Evidence::Live,
        subtitle_download,
    ),
    get(
        "files.start-from",
        "/v2/files/{id}/start-from",
        Access::Account,
        &[],
        Evidence::Live,
        start_from,
    ),
    Operation {
        name: "files.start-from.set",
        method: Method::Post,
        path: "/v2/files/{id}/start-from/set",
        access: Access::Account,
        query: &[],
        form: &[("time", OptionKind::Seconds)],
        evidence: Evidence::Live,
        answer: set_start_from,
    },
    Operation {
        name: "files.start-from.save",
        method: Method::Post,
        path: "/v2/files/{id}/start-from",
        access: Access::Account,
        query: &[],
        form: &[("time", OptionKind::Seconds)],
        evidence: Evidence::Live,
        answer: set_start_from,
    },
    Operation {
        name: "files.start-from.clear",
        method: Method::Post,
        path: "/v2/files/{id}/start-from/delete",
        access: Access::Account,
        query: &[],
        form: &[],
        evidence: Evidence::Live,
        answer: clear_start_from,
    },
    get(
        "files.url",
        "/v2/files/{id}/url",
        Access::Account,
        &[],
        Evidence::Live,
        storage_url,
    ),
    get(
        "files.download",
        "/v2/files/{id}/download",
        Access::Media,
        &[],
        Evidence::Live,
        download,
    ),
    get(
        "files.xspf",
        "/v2/files/{id}/xspf",
        Access::Media,
        &[],
        Evidence::Live,
        xspf,
    ),
    get(
        "files.start-from.delete",
        "/v2/files/{id}/start-from/delete",
        Access::Account,
        &[],
        Evidence::Live,
        clear_start_from,
    ),
    get(
        "files.stream",
        "/v2/files/{id}/stream",
        Access::Media,
        &[],
        Evidence::Live,
        stream,
    ),
    get(
        "files.hls",
        "/v2/files/{id}/hls/media.m3u8",
        Access::Media,
        &[
            ("max_subtitle_count", OptionKind::Integer),
            ("original", OptionKind::Flag),
            ("subtitle_key", OptionKind::OneOf(&["all"])),
            ("subtitle_languages", OptionKind::Text),
        ],
        Evidence::Live,
        hls_master,
    ),
    get(
        "media.hls.video",
        "/hls/playlist/{key}/index-v1-a1.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
        hls_video,
    ),
    get(
        "media.hls.keyframes",
        "/hls/playlist/{key}/iframes-v1-a1.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
        hls_keyframes,
    ),
    get(
        "media.hls.audio",
        "/hls/playlist/{key}/index-a1.m3u8",
        Access::Media,
        &[],
        Evidence::Assumed,
        hls_audio,
    ),
    get(
        "media.hls.audio-second",
        "/hls/playlist/{key}/index-a2.m3u8",
        Access::Media,
        &[],
        Evidence::Assumed,
        hls_audio_second,
    ),
    get(
        "media.hls.subtitles",
        "/hls/playlist/{key}/index.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
        hls_subtitles,
    ),
    get(
        "media.hls.segment",
        "/hls/stream-new/{key}/{segment}",
        Access::Media,
        &[],
        Evidence::Live,
        hls_segment,
    ),
    get(
        "media.hls.audio-segment",
        "/hls/stream-audio/{key}/{segment}",
        Access::Media,
        &[],
        Evidence::Assumed,
        hls_audio_segment,
    ),
    get(
        "media.hls.subtitle-segment",
        "/hls/stream/{key}/{segment}",
        Access::Media,
        &[],
        Evidence::Live,
        hls_subtitle_segment,
    ),
    get(
        "media.content",
        "/stream/{id}",
        Access::Media,
        &[
            ("u", OptionKind::Text),
            ("stream", OptionKind::OneOf(&["1"])),
        ],
        Evidence::Live,
        content,
    ),
    get(
        "media.download",
        "/download/{id}",
        Access::Media,
        &[("u", OptionKind::Text)],
        Evidence::Live,
        content,
    ),
];

fn subtitles(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = any_file(state, call)?;
    let found = state.files.subtitles(file);
    let tracks: Vec<_> = found
        .iter()
        .map(|track| subtitle(call, file, track))
        .collect();
    let default = tracks
        .get(default_track(&found).unwrap_or(0))
        .map_or(Value::Null, |track| track["key"].clone());
    ok(json!({ "default": default, "subtitles": tracks }))
}

/// The first one that wants it, because a stream can have only one.
fn default_track(tracks: &[&File]) -> Option<usize> {
    tracks
        .iter()
        .position(|track| track.language.as_ref().is_some_and(|known| known.default))
}

fn subtitle_download(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = any_file(state, call)?;
    let track = state
        .files
        .subtitles(file)
        .into_iter()
        .find(|track| format!("download-{}", track.id) == call.key())
        .ok_or_else(|| ApiError::new(404, "SUBTITLE_NOT_FOUND", "Subtitle could not be found."))?;
    subtitle_text(track, call.query.contains_key("format"))
}

fn start_from(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let start_from = match content_file(state, call)?.kind {
        Kind::Video { start_from } => start_from,
        _ => 0,
    };
    ok(json!({ "start_from": start_from }))
}

fn set_start_from(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state.account.saves_positions()?;
    let id = content_file(state, call)?.id;
    let seconds = call
        .form
        .get("time")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite())
        .ok_or_else(|| ApiError::invalid_value("time"))?;
    if seconds < 0.0 {
        return Err(ApiError::new(400, "BadRequest", "time can't be negative"));
    }
    state.files.set_start_from(id, seconds as u64);
    ok(json!({}))
}

fn clear_start_from(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = content_file(state, call)?.id;
    state.files.set_start_from(id, 0);
    ok(json!({}))
}

fn stream(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = content_file(state, call)?.id;
    Ok(Reply::Redirect(content_url(call.base, call.setup, id)))
}

fn storage_url(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = content_file(state, call)?.id;
    ok(json!({ "url": download_url(call, id) }))
}

fn download(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = content_file(state, call)?.id;
    Ok(Reply::Redirect(download_url(call, id)))
}

fn xspf(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = call.path.id.unwrap_or(ROOT);
    let file = state.files.get(id).ok_or_else(ApiError::not_found)?;
    let mut played = vec![file];
    if file.kind == Kind::Folder {
        played = state.files.children(id);
        played.retain(|file| matches!(file.kind, Kind::Video { .. }));
    }
    if played.is_empty() {
        return Err(ApiError::not_found());
    }
    let tracks: String = played
        .iter()
        .map(|file| {
            let title = escaped(&file.name);
            let url = escaped(&download_url(call, file.id));
            format!("<track><title>{title}</title><location>{url}</location></track>")
        })
        .collect();
    Ok(Reply::Text {
        content_type: "application/xspf+xml",
        text: format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <playlist version=\"1\" xmlns=\"http://xspf.org/ns/0/\">\
             <trackList>{tracks}</trackList></playlist>\n"
        ),
        download_name: Some(format!("{}.xspf", file.stem())),
        cache_control: None,
    })
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn hls_master(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = content_file(state, call)?;
    let id = file.id;
    if !matches!(file.kind, Kind::Video { .. }) {
        return Err(ApiError::new(
            400,
            "INVALID_MEDIA",
            "No media info available",
        ));
    }
    can_stream(state, file)?;
    let default_limit = if state.account.is_on("hide_subtitles") {
        "0"
    } else {
        "-1"
    };
    let limit = call
        .query
        .get("max_subtitle_count")
        .map_or(default_limit, String::as_str)
        .parse()
        .unwrap_or(usize::MAX);
    let mut found = state.files.subtitles(file);
    found.truncate(limit);
    let default = default_track(&found);
    let tracks: Vec<_> = found
        .iter()
        .enumerate()
        .map(|(place, track)| SubtitleLink {
            language: track.language.clone(),
            is_default: default == Some(place),
            name: track.stem().to_owned(),
            url: signed(
                call,
                &format!("/hls/playlist/{}/index.m3u8", subtitle_key(track)),
            ),
        })
        .collect();
    let video = signed(call, &format!("/hls/playlist/video-{id}/index-v1-a1.m3u8"));
    let keyframes = signed(
        call,
        &format!("/hls/playlist/video-{id}/iframes-v1-a1.m3u8"),
    );
    let audio: Vec<_> = if state.multi_audio {
        (0..media::MULTI.audio.len())
            .map(|track| {
                signed(
                    call,
                    &format!("/hls/playlist/audio-{id}/index-a{}.m3u8", track + 1),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    state.files.mark_accessed(id, call.now);
    Ok(playlist(media::master_playlist(
        &video, &keyframes, &audio, &tracks,
    )))
}

fn hls_video(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = keyed_video(state, call.key())?;
    let segments = if state.multi_audio {
        &media::MULTI.segments
    } else {
        &media::CLIP.segments
    };
    Ok(playlist(media::segment_playlist(segments, |number| {
        segment_url(call, id, number)
    })))
}

fn hls_keyframes(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = keyed_video(state, call.key())?;
    let keyframes = if state.multi_audio {
        &media::MULTI.keyframes
    } else {
        &media::CLIP.keyframes
    };
    Ok(playlist(media::keyframe_playlist(keyframes, |number| {
        segment_url(call, id, number)
    })))
}

fn hls_audio(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    hls_audio_track(state, call, 0)
}

fn hls_audio_second(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    hls_audio_track(state, call, 1)
}

fn hls_audio_track(state: &mut State, call: &Call<'_>, track: usize) -> Result<Reply, ApiError> {
    let id = keyed_audio(state, call.key())?;
    if !state.multi_audio {
        return Err(ApiError::not_found());
    }
    let segments = &media::MULTI.audio[track].segments;
    Ok(playlist(media::segment_playlist(segments, |number| {
        audio_segment_url(call, id, track, number)
    })))
}

fn hls_subtitles(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let track = keyed_subtitle(state, call.key())?;
    let url = signed(
        call,
        &format!("/hls/stream/{}/seg-1.vtt", subtitle_key(track)),
    );
    Ok(playlist(media::subtitle_playlist(&track.text(), &url)))
}

fn hls_segment(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let name = call.path.text.get(1).ok_or_else(ApiError::not_found)?;
    keyed_video(state, call.key())?;
    let bytes = if state.multi_audio {
        media::video_segment(name)
    } else {
        media::segment(name)
    }
    .ok_or_else(ApiError::not_found)?;
    Ok(segment_reply(bytes))
}

fn hls_audio_segment(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let name = call.path.text.get(1).ok_or_else(ApiError::not_found)?;
    keyed_audio(state, call.key())?;
    if !state.multi_audio {
        return Err(ApiError::not_found());
    }
    let bytes = media::audio_segment(name)
        .map(|(_, bytes)| bytes)
        .ok_or_else(ApiError::not_found)?;
    Ok(segment_reply(bytes))
}

fn segment_reply(bytes: &'static [u8]) -> Reply {
    Reply::Content {
        content_type: "video/MP2T",
        bytes: Bytes::from_static(bytes),
        name: None,
    }
}

fn hls_subtitle_segment(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let track = keyed_subtitle(state, call.key())?;
    if call.path.text.get(1).is_none_or(|name| name != "seg-1.vtt") {
        return Err(ApiError::not_found());
    }
    Ok(Reply::Text {
        content_type: "text/vtt; charset=utf-8",
        text: media::webvtt(&track.text()),
        download_name: None,
        cache_control: Some("no-cache"),
    })
}

fn content(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = content_file(state, call)?;
    let reply = Reply::Content {
        content_type: file.content_type(),
        bytes: file.content.bytes.clone(),
        name: Some(file.name.clone()),
    };
    let id = file.id;
    state.files.mark_accessed(id, call.now);
    Ok(reply)
}

fn subtitle(call: &Call<'_>, file: &File, track: &File) -> Value {
    let key = subtitle_key(track);
    let (language, code) = track
        .language
        .as_ref()
        .map_or(("Undetermined", "und"), |known| (&known.name, &known.code));
    json!({
        "format": "srt",
        "key": key,
        "language": language,
        "language_code": code,
        "name": track.name,
        "source": "folder",
        "url": signed(call, &format!("/v2/files/{}/subtitles/download-{}", file.id, track.id)),
    })
}

fn subtitle_text(track: &File, as_webvtt: bool) -> Result<Reply, ApiError> {
    let (content_type, text, name) = if as_webvtt {
        (
            "text/vtt; charset=utf-8",
            media::webvtt(&track.text()),
            format!("{}.vtt", track.stem()),
        )
    } else {
        (
            "application/x-subrip; charset=utf-8",
            track.text().into_owned(),
            track.name.clone(),
        )
    };
    Ok(Reply::Text {
        content_type,
        text,
        download_name: Some(name),
        cache_control: None,
    })
}

fn playlist(text: String) -> Reply {
    Reply::Text {
        content_type: PLAYLIST,
        text,
        download_name: None,
        cache_control: None,
    }
}

fn keyed_video(state: &State, key: &str) -> Result<u64, ApiError> {
    keyed_stream(state, key, "video-")
}

fn keyed_audio(state: &State, key: &str) -> Result<u64, ApiError> {
    keyed_stream(state, key, "audio-")
}

fn keyed_stream(state: &State, key: &str, prefix: &str) -> Result<u64, ApiError> {
    let file = key
        .strip_prefix(prefix)
        .and_then(|id| id.parse().ok())
        .and_then(|id| state.files.get(id))
        .filter(|file| matches!(file.kind, Kind::Video { .. }))
        .ok_or_else(ApiError::not_found)?;
    can_stream(state, file)?;
    Ok(file.id)
}

/// The stream is cut in advance, so there is none for other videos.
fn can_stream(state: &State, file: &File) -> Result<(), ApiError> {
    if file.content.is_clip() || state.conversions.is_completed(file.id) {
        return Ok(());
    }
    let message = "putemu makes a stream only for its own sample video";
    Err(ApiError::unknown(message.to_owned()))
}

fn keyed_subtitle<'a>(state: &'a State, key: &str) -> Result<&'a File, ApiError> {
    key.strip_prefix("subtitle-")
        .and_then(|id| id.parse().ok())
        .and_then(|id| state.files.get(id))
        .filter(|file| file.kind == Kind::Text)
        .ok_or_else(ApiError::not_found)
}

fn subtitle_key(track: &File) -> String {
    format!("subtitle-{}", track.id)
}

pub fn signed(call: &Call<'_>, path: &str) -> String {
    let token = &call.setup.download_token;
    format!("{}{path}?oauth_token={token}", call.base)
}

pub fn content_url(base: &str, setup: &Setup, id: u64) -> String {
    let token = &setup.download_token;
    format!("{base}/stream/{id}?u=file-{id}&stream=1&oauth_token={token}")
}

fn download_url(call: &Call<'_>, id: u64) -> String {
    let token = &call.setup.download_token;
    format!(
        "{}/download/{id}?u=file-{id}&oauth_token={token}",
        call.base
    )
}

fn segment_url(call: &Call<'_>, id: u64, number: usize) -> String {
    signed(
        call,
        &format!("/hls/stream-new/video-{id}/seg-{number}-v1-a1.ts"),
    )
}

fn audio_segment_url(call: &Call<'_>, id: u64, track: usize, number: usize) -> String {
    signed(
        call,
        &format!(
            "/hls/stream-audio/audio-{id}/seg-{number}-a{}.ts",
            track + 1
        ),
    )
}
