use jiff::Timestamp;
use serde_json::{Map, Value, json};

use crate::media::{self, CLIP, SubtitleLink};
use crate::operation::{Access, Op, Operation, PathValues, Values};
use crate::world::{DOWNLOAD_TOKEN, File, Kind, ROOT, Session, USER_ID, World};

const DEFAULT_PAGE: usize = 1000;
const PLAYLIST: &str = "application/vnd.apple.mpegurl";

#[derive(Debug)]
pub struct Call<'a> {
    pub operation: &'static Operation,
    pub path: PathValues,
    pub query: Values,
    pub form: Values,
    pub token: Option<String>,
    /// The address that the client used, so links in the reply work for it.
    pub base: &'a str,
    pub now: Timestamp,
}

#[derive(Debug)]
pub enum Reply {
    Json(Value),
    Redirect(String),
    Text {
        content_type: &'static str,
        text: String,
        download_name: Option<String>,
        cache_control: Option<&'static str>,
    },
    Content {
        content_type: &'static str,
        bytes: &'static [u8],
        name: Option<String>,
    },
}

#[derive(Debug, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub error_type: &'static str,
    pub message: String,
    pub extra: Value,
}

impl ApiError {
    pub fn new(status: u16, error_type: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            error_type,
            message: message.into(),
            extra: json!({}),
        }
    }

    pub fn body(&self) -> Value {
        json!({
            "error_id": null,
            "error_message": self.message,
            "error_type": self.error_type,
            "error_uri": "http://api.put.io/v2/docs",
            "extra": self.extra,
            "status": "ERROR",
            "status_code": self.status,
        })
    }

    fn not_found() -> Self {
        Self::new(
            404,
            "NotFound",
            "The requested URL was not found on the server. If you entered the URL manually \
             please check your spelling and try again.",
        )
    }

    fn unauthorized() -> Self {
        Self::new(
            401,
            "Unauthorized",
            "The server could not verify that you are authorized to access the URL requested. \
             You either supplied the wrong credentials (e.g. a bad password), or your browser \
             doesn't understand how to supply the credentials required.",
        )
    }

    fn not_understood(status: u16, error_type: &'static str) -> Self {
        let message =
            "The browser (or proxy) sent a request that this server could not understand.";
        Self::new(status, error_type, message)
    }

    fn invalid_value(key: &str) -> Self {
        Self::new(400, "BadRequest", format!("Invalid value for key: '{key}'"))
    }

    fn about_file(status: u16, error_type: &'static str, message: &str, id: u64) -> Self {
        Self {
            extra: json!({ "file_id": id }),
            ..Self::new(status, error_type, message)
        }
    }
}

pub fn answer(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let session = call.token.as_deref().and_then(|token| world.session(token));
    match (call.operation.access, &session) {
        (Access::Public, _)
        | (Access::Account, Some(Session::Account { .. }))
        | (Access::Media | Access::Subtitle, Some(_)) => {}
        (Access::Account, Some(Session::Download)) => {
            return Err(ApiError::not_understood(401, "invalid_scope"));
        }
        (Access::Media, None) => {
            let message = "You have to login with proper credentials";
            return Err(ApiError::new(401, "Unauthorized", message));
        }
        (Access::Account | Access::Subtitle, None) => return Err(ApiError::unauthorized()),
    }

    match call.operation.op {
        Op::CodeCreate => {
            let code = world.create_code();
            let qr_code_url = format!("{}/v2/oauth2/oob/qr/{code}", call.base);
            ok(json!({ "code": code, "qr_code_url": qr_code_url }))
        }
        Op::CodeCheck => {
            let token = world
                .code_token(call.key())
                .ok_or_else(ApiError::not_found)?;
            ok(json!({ "oauth_token": token }))
        }
        Op::TokenValidate => Ok(Reply::Json(match session {
            Some(Session::Account { token_id }) => json!({
                "result": true, "token_id": token_id, "token_scope": "default", "user_id": USER_ID,
            }),
            _ => json!({
                "result": false, "token_id": null, "token_scope": null, "user_id": null,
            }),
        })),
        Op::AccountInfo => ok(json!({ "info": account_info(world, call) })),
        Op::AccountSettings => ok(json!({ "settings": world.account.settings })),
        Op::Config => ok(json!({ "config": world.account.config })),
        Op::FilesList => files_list(world, call),
        Op::FilesListContinue => files_list_continue(world, call),
        Op::Subtitles => {
            let file = any_file(world, call)?;
            let tracks: Vec<_> = world
                .subtitles(file)
                .iter()
                .map(|track| subtitle(call, file, track))
                .collect();
            let default = tracks
                .first()
                .map_or(Value::Null, |track| track["key"].clone());
            ok(json!({ "default": default, "subtitles": tracks }))
        }
        Op::SubtitleDownload => {
            let file = any_file(world, call)?;
            let track = world
                .subtitles(file)
                .into_iter()
                .find(|track| format!("download-{}", track.id) == call.key())
                .ok_or_else(|| {
                    ApiError::new(404, "SUBTITLE_NOT_FOUND", "Subtitle could not be found.")
                })?;
            subtitle_text(track, call.query.contains_key("format"))
        }
        Op::NextFile => {
            let file = any_file(world, call)?;
            let file_type = call
                .query
                .get("file_type")
                .ok_or_else(|| ApiError::invalid_value("file_type"))?;
            let next = world
                .next_file(file, file_type)
                .ok_or_else(ApiError::not_found)?;
            let next = json!({ "id": next.id, "name": next.name, "parent_id": next.parent });
            ok(json!({ "next_file": next }))
        }
        Op::StartFromGet => {
            let start_from = match content_file(world, call)?.kind {
                Kind::Video { start_from } => start_from,
                _ => 0,
            };
            ok(json!({ "start_from": start_from }))
        }
        Op::StartFromSet => {
            let id = content_file(world, call)?.id;
            let seconds = call
                .form
                .get("time")
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|seconds| seconds.is_finite())
                .ok_or_else(|| ApiError::invalid_value("time"))?;
            if seconds < 0.0 {
                return Err(ApiError::new(400, "BadRequest", "time can't be negative"));
            }
            world.set_start_from(id, seconds as u64);
            ok(json!({}))
        }
        Op::StartFromDelete => {
            let id = content_file(world, call)?.id;
            world.set_start_from(id, 0);
            ok(json!({}))
        }
        Op::Mp4Status => {
            let id = any_file(world, call)?.id;
            ok(json!({ "mp4": { "id": id, "status": "NOT_AVAILABLE" } }))
        }
        Op::Mp4Stream => {
            any_file(world, call)?;
            Err(ApiError::new(404, "MP4_NOT_FOUND", "mp4 not found"))
        }
        Op::Stream => {
            let id = content_file(world, call)?.id;
            Ok(Reply::Redirect(content_url(call.base, id)))
        }
        Op::HlsMaster => hls_master(world, call),
        Op::HlsVideo => {
            let id = keyed_video(world, call.key())?;
            Ok(playlist(media::video_playlist(|number| {
                segment_url(call.base, id, number)
            })))
        }
        Op::HlsKeyframes => {
            let id = keyed_video(world, call.key())?;
            Ok(playlist(media::keyframe_playlist(|number| {
                segment_url(call.base, id, number)
            })))
        }
        Op::HlsSubtitles => {
            let (track, text) = keyed_subtitle(world, call.key())?;
            let url = signed(
                call.base,
                &format!("/hls/stream/{}/seg-1.vtt", subtitle_key(track)),
            );
            Ok(playlist(media::subtitle_playlist(text, &url)))
        }
        Op::HlsSegment => {
            keyed_video(world, call.key())?;
            let bytes = call
                .path
                .text
                .get(1)
                .and_then(|name| media::segment(name))
                .ok_or_else(ApiError::not_found)?;
            Ok(Reply::Content {
                content_type: "video/MP2T",
                bytes,
                name: None,
            })
        }
        Op::HlsSubtitleSegment => {
            let (_, text) = keyed_subtitle(world, call.key())?;
            if call.path.text.get(1).is_none_or(|name| name != "seg-1.vtt") {
                return Err(ApiError::not_found());
            }
            Ok(Reply::Text {
                content_type: "text/vtt; charset=utf-8",
                text: media::webvtt(text),
                download_name: None,
                cache_control: Some("no-cache"),
            })
        }
        Op::Content => {
            let file = content_file(world, call)?;
            let reply = Reply::Content {
                content_type: content_type(file),
                bytes: file.bytes(),
                name: Some(file.name.clone()),
            };
            let id = file.id;
            world.mark_accessed(id, call.now);
            Ok(reply)
        }
        Op::Screenshot | Op::Thumbnail => Ok(Reply::Content {
            content_type: "image/jpeg",
            bytes: media::FRAME,
            name: None,
        }),
        Op::FileIcon | Op::Avatar => Ok(Reply::Content {
            content_type: "image/png",
            bytes: media::ICON,
            name: None,
        }),
    }
}

impl Call<'_> {
    fn key(&self) -> &str {
        self.path.text.first().map_or("", String::as_str)
    }

    fn flag(&self, name: &str) -> bool {
        self.query.get(name).is_some_and(|value| value == "1")
    }

    fn page_size(&self) -> usize {
        self.query
            .get("per_page")
            .or_else(|| self.form.get("per_page"))
            .and_then(|value| value.parse().ok())
            .filter(|size| *size > 0)
            .unwrap_or(DEFAULT_PAGE)
    }
}

fn ok(mut body: Value) -> Result<Reply, ApiError> {
    body["status"] = json!("OK");
    Ok(Reply::Json(body))
}

fn playlist(text: String) -> Reply {
    Reply::Text {
        content_type: PLAYLIST,
        text,
        download_name: None,
        cache_control: None,
    }
}

fn any_file<'a>(world: &'a World, call: &Call<'_>) -> Result<&'a File, ApiError> {
    let id = call.path.id.unwrap_or(ROOT);
    world
        .file(id)
        .ok_or_else(|| ApiError::about_file(404, "FileNotFound", "File not found.", id))
}

fn content_file<'a>(world: &'a World, call: &Call<'_>) -> Result<&'a File, ApiError> {
    let file = any_file(world, call)?;
    if file.kind == Kind::Folder {
        let message = "The ID does not belong to a file.";
        return Err(ApiError::about_file(400, "NotFile", message, file.id));
    }
    Ok(file)
}

fn account_info(world: &World, call: &Call<'_>) -> Value {
    let account = &world.account;
    let used = world.file(ROOT).map_or(0, |root| world.size(root));
    let mut info = json!({
        "account_active": true,
        "account_status": "active",
        "avatar_url": format!("{}/avatars/{}.png", call.base, account.username),
        "can_create_sub_account": false,
        "disk": {
            "avail": account.disk_size.saturating_sub(used),
            "size": account.disk_size,
            "used": used,
        },
        "family_owner": account.username,
        "files_will_be_deleted_at": null,
        "is_eligible_for_friend_invitation": false,
        "is_sub_account": false,
        "mail": account.mail,
        "monthly_bandwidth_usage": 0,
        "password_last_changed_at": null,
        "private_download_host_ip": null,
        "settings": account.settings,
        "trash_size": 0,
        "user_id": USER_ID,
        "username": account.username,
        "warnings": {},
    });
    if call.flag("download_token") {
        info["download_token"] = json!(DOWNLOAD_TOKEN);
    }
    if call.flag("features") {
        info["features"] = json!({});
    }
    info
}

fn files_list(world: &World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let parent = call
        .query
        .get("parent_id")
        .and_then(|value| value.parse().ok())
        .map_or(world.file(ROOT), |id| world.file(id))
        .ok_or_else(ApiError::not_found)?;
    let mut body = page(world, call, parent.id, 0);
    body["parent"] = parent_json(world, call, parent);
    if parent.kind == Kind::Folder {
        body["total"] = json!(world.children(parent.id).len());
    }
    if call.flag("breadcrumbs") {
        body["breadcrumbs"] = world
            .ancestors(parent)
            .into_iter()
            .map(|folder| json!([folder.id, folder.name]))
            .collect();
    }
    ok(body)
}

fn files_list_continue(world: &World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let (folder, start) = call
        .form
        .get("cursor")
        .and_then(|cursor| cursor.strip_prefix("putemu-"))
        .and_then(|cursor| cursor.split_once('-'))
        .and_then(|(folder, start)| Some((folder.parse().ok()?, start.parse().ok()?)))
        .ok_or_else(|| ApiError::not_understood(400, "BadRequest"))?;
    ok(page(world, call, folder, start))
}

fn page(world: &World, call: &Call<'_>, folder: u64, start: usize) -> Value {
    let children = world.children(folder);
    let end = start.saturating_add(call.page_size());
    let cursor = (end < children.len()).then(|| format!("putemu-{folder}-{end}"));
    let files: Vec<_> = children
        .into_iter()
        .skip(start)
        .take(end - start)
        .map(|file| Value::Object(file_json(world, call, file)))
        .collect();
    json!({ "cursor": cursor, "files": files })
}

fn file_json(world: &World, call: &Call<'_>, file: &File) -> Map<String, Value> {
    let base = call.base;
    let (icon, screenshot) = match file.kind {
        Kind::Folder => (format!("{base}/images/file_types/folder.png"), None),
        Kind::Text { .. } => (format!("{base}/images/file_types/text.png"), None),
        Kind::Video { .. } => (
            format!("{base}/thumbnails/thumbnail-{}.jpg", file.id),
            Some(format!("{base}/screenshots/screenshot-{}.jpg", file.id)),
        ),
    };
    let crc32 =
        (file.kind != Kind::Folder).then(|| format!("{:08x}", crc32fast::hash(file.bytes())));
    let mut json = Map::new();
    let mut put = |name: &str, value: Value| json.insert(name.to_owned(), value);
    put("content_type", json!(content_type(file)));
    put("crc32", json!(crc32));
    put("created_at", json!(file.created_at));
    put("extension", json!(file.extension()));
    put("file_type", json!(file.file_type()));
    put("first_accessed_at", json!(file.first_accessed_at));
    put("folder_type", json!("REGULAR"));
    put("icon", json!(icon));
    put("id", json!(file.id));
    put("is_hidden", json!(false));
    put("is_mp4_available", json!(false));
    put("is_shared", json!(false));
    put("name", json!(file.name));
    put("opensubtitles_hash", Value::Null);
    put("parent_id", json!(file.parent));
    put("screenshot", json!(screenshot));
    put("sha1", json!(""));
    put("size", json!(world.size(file)));
    put("updated_at", json!(file.updated_at));
    match file.kind {
        Kind::Folder => put("sort_by", json!("NAME_ASC")),
        Kind::Video { start_from } => put("start_from", json!(start_from)),
        Kind::Text { .. } => None,
    };
    json
}

fn parent_json(world: &World, call: &Call<'_>, file: &File) -> Value {
    let mut json = file_json(world, call, file);
    if !matches!(file.kind, Kind::Video { .. }) {
        return Value::Object(json);
    }
    let mut put = |name: &str, value: Value| json.insert(name.to_owned(), value);
    if call.flag("mp4_status_parent") {
        put("mp4_size", Value::Null);
        put("need_convert", json!(false));
    }
    if call.flag("stream_url_parent") {
        put("stream_url", json!(content_url(call.base, file.id)));
    }
    if call.flag("video_metadata_parent") {
        put(
            "video_metadata",
            json!({
                "aspect_ratio": 640.0 / 360.0,
                "codec": "h264",
                "duration": CLIP.seconds,
                "height": 360,
                "width": 640,
            }),
        );
    }
    if call.flag("media_info_parent") {
        put("media_info", media_info());
    }
    Value::Object(json)
}

fn media_info() -> Value {
    json!({
        "format": { "bit_rate": CLIP.bit_rate, "duration": CLIP.seconds, "name": "mp4" },
        "mime_type": "video/mp4",
        "playback_issues": [],
        "streams": [
            {
                "bit_depth": 8,
                "bit_rate": CLIP.video_bit_rate,
                "codec_name": "h264",
                "codec_type": "video",
                "dolby_vision_profile": null,
                "frame_rate": 24.0,
                "hdr": false,
                "height": 360,
                "level": 31,
                "profile": "High",
                "rfc6381_codec": "avc1.64001F",
                "width": 640,
            },
            {
                "channels": 2,
                "codec_name": "aac",
                "codec_type": "audio",
                "default": true,
                "language": null,
                "rfc6381_codec": "mp4a.40.2",
            },
        ],
    })
}

fn content_type(file: &File) -> &'static str {
    match file.kind {
        Kind::Folder => "application/x-directory",
        Kind::Video { .. } => "video/mp4",
        Kind::Text { .. } => "application/x-subrip",
    }
}

fn subtitle(call: &Call<'_>, file: &File, track: &File) -> Value {
    let key = subtitle_key(track);
    json!({
        "format": "srt",
        "key": key,
        "language": "Undetermined",
        "language_code": "und",
        "name": track.name,
        "source": "folder",
        "url": signed(call.base, &format!("/v2/files/{}/subtitles/download-{}", file.id, track.id)),
    })
}

fn subtitle_text(track: &File, as_webvtt: bool) -> Result<Reply, ApiError> {
    let Kind::Text { text } = track.kind else {
        return Err(ApiError::not_found());
    };
    let (content_type, text, name) = if as_webvtt {
        (
            "text/vtt; charset=utf-8",
            media::webvtt(text),
            format!("{}.vtt", track.stem()),
        )
    } else {
        (
            "application/x-subrip; charset=utf-8",
            text.to_owned(),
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

fn hls_master(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = content_file(world, call)?;
    let id = file.id;
    if !matches!(file.kind, Kind::Video { .. }) {
        return Err(ApiError::new(
            400,
            "INVALID_MEDIA",
            "No media info available",
        ));
    }
    let limit = call
        .query
        .get("max_subtitle_count")
        .and_then(|value| value.parse().ok())
        .unwrap_or(usize::MAX);
    let tracks: Vec<_> = world
        .subtitles(file)
        .into_iter()
        .take(limit)
        .map(|track| SubtitleLink {
            name: track.stem().to_owned(),
            url: signed(
                call.base,
                &format!("/hls/playlist/{}/index.m3u8", subtitle_key(track)),
            ),
        })
        .collect();
    let video = signed(
        call.base,
        &format!("/hls/playlist/video-{id}/index-v1-a1.m3u8"),
    );
    let keyframes = signed(
        call.base,
        &format!("/hls/playlist/video-{id}/iframes-v1-a1.m3u8"),
    );
    world.mark_accessed(id, call.now);
    Ok(playlist(media::master_playlist(
        &video, &keyframes, &tracks,
    )))
}

fn keyed_video(world: &World, key: &str) -> Result<u64, ApiError> {
    key.strip_prefix("video-")
        .and_then(|id| id.parse().ok())
        .filter(|id| {
            world
                .file(*id)
                .is_some_and(|file| matches!(file.kind, Kind::Video { .. }))
        })
        .ok_or_else(ApiError::not_found)
}

fn keyed_subtitle<'a>(world: &'a World, key: &str) -> Result<(&'a File, &'static str), ApiError> {
    key.strip_prefix("subtitle-")
        .and_then(|id| id.parse().ok())
        .and_then(|id| world.file(id))
        .and_then(|file| match file.kind {
            Kind::Text { text } => Some((file, text)),
            _ => None,
        })
        .ok_or_else(ApiError::not_found)
}

fn subtitle_key(track: &File) -> String {
    format!("subtitle-{}", track.id)
}

fn signed(base: &str, path: &str) -> String {
    format!("{base}{path}?oauth_token={DOWNLOAD_TOKEN}")
}

fn content_url(base: &str, id: u64) -> String {
    format!("{base}/stream/{id}?u=file-{id}&stream=1&oauth_token={DOWNLOAD_TOKEN}")
}

fn segment_url(base: &str, id: u64, number: usize) -> String {
    signed(
        base,
        &format!("/hls/stream-new/video-{id}/seg-{number}-v1-a1.ts"),
    )
}
