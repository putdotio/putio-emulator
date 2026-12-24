use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::playback::content_url;
use crate::api::{ApiError, Call, Reply, ok};
use crate::media::{self, CLIP};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::State;

pub const ROOT: u64 = 0;
pub const SAMPLE_VIDEO: u64 = 1001;
const DEFAULT_PAGE: usize = 1000;
const FILE_TYPES: OptionKind = OptionKind::OneOf(&[
    "FOLDER", "FILE", "AUDIO", "VIDEO", "IMAGE", "ARCHIVE", "PDF", "TEXT", "SWF",
]);

pub const OPERATIONS: &[Operation] = &[
    get(
        "files.list",
        "/v2/files/list",
        Access::Account,
        &[
            ("parent_id", OptionKind::Number),
            ("per_page", OptionKind::Number),
            ("breadcrumbs", OptionKind::Flag),
            ("media_info_parent", OptionKind::Flag),
            ("mp4_status_parent", OptionKind::Flag),
            ("mp4_stream_url_parent", OptionKind::Flag),
            ("stream_url_parent", OptionKind::Flag),
            ("video_metadata_parent", OptionKind::Flag),
        ],
        Evidence::Live,
        list,
    ),
    Operation {
        name: "files.list.continue",
        method: Method::Post,
        path: "/v2/files/list/continue",
        access: Access::Account,
        query: &[("per_page", OptionKind::Number)],
        form: &[
            ("cursor", OptionKind::Text),
            ("per_page", OptionKind::Number),
        ],
        evidence: Evidence::Live,
        answer: list_continue,
    },
    get(
        "files.next",
        "/v2/files/{id}/next-file",
        Access::Account,
        &[("file_type", FILE_TYPES)],
        Evidence::Live,
        next,
    ),
    get(
        "media.screenshot",
        "/screenshots/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
        frame,
    ),
    get(
        "media.thumbnail",
        "/thumbnails/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
        frame,
    ),
    get(
        "media.icon",
        "/images/file_types/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
        icon,
    ),
];

#[derive(Debug)]
pub struct Files(BTreeMap<u64, File>);

#[derive(Clone, Debug)]
pub struct File {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    pub first_accessed_at: Option<String>,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Video { start_from: u64 },
    Text { text: &'static str },
}

impl File {
    pub fn file_type(&self) -> &'static str {
        match self.kind {
            Kind::Folder => "FOLDER",
            Kind::Video { .. } => "VIDEO",
            Kind::Text { .. } => "TEXT",
        }
    }

    pub fn bytes(&self) -> &'static [u8] {
        match self.kind {
            Kind::Folder => &[],
            Kind::Video { .. } => media::VIDEO,
            Kind::Text { text } => text.as_bytes(),
        }
    }

    pub fn stem(&self) -> &str {
        self.name
            .rsplit_once('.')
            .map_or(self.name.as_str(), |(stem, _)| stem)
    }

    pub fn extension(&self) -> Option<&str> {
        match self.kind {
            Kind::Folder => None,
            _ => self.name.rsplit_once('.').map(|(_, extension)| extension),
        }
    }
}

impl Files {
    pub fn sample() -> Self {
        let video = Kind::Video { start_from: 0 };
        let text = Kind::Text {
            text: media::SUBTITLE,
        };
        let files = [
            (ROOT, None, "Your Files", Kind::Folder),
            (101, Some(ROOT), "Films", Kind::Folder),
            (102, Some(ROOT), "Shows", Kind::Folder),
            (103, Some(102), "Low Tide", Kind::Folder),
            (
                SAMPLE_VIDEO,
                Some(101),
                "Northbound (2019).mp4",
                video.clone(),
            ),
            (1002, Some(101), "Northbound (2019).en.srt", text),
            (1003, Some(103), "Low Tide – Episode 1.mp4", video.clone()),
            (1004, Some(103), "Low Tide – Episode 2.mp4", video),
        ]
        .into_iter()
        .map(|(id, parent, name, kind)| {
            let file = File {
                id,
                parent,
                name: name.to_owned(),
                created_at: "2026-01-05T12:00:00".to_owned(),
                updated_at: "2026-01-05T12:00:00".to_owned(),
                first_accessed_at: None,
                kind,
            };
            (id, file)
        })
        .collect();
        Self(files)
    }

    pub fn get(&self, id: u64) -> Option<&File> {
        self.0.get(&id)
    }

    pub fn children(&self, folder: u64) -> Vec<&File> {
        let mut files: Vec<_> = self
            .0
            .values()
            .filter(|file| file.parent == Some(folder))
            .collect();
        files.sort_by_key(|file| file.name.to_lowercase());
        files
    }

    pub fn size(&self, file: &File) -> u64 {
        match file.kind {
            Kind::Folder => self
                .children(file.id)
                .into_iter()
                .map(|child| self.size(child))
                .sum(),
            _ => file.bytes().len() as u64,
        }
    }

    /// The folders above a file, from the root down.
    pub fn ancestors(&self, file: &File) -> Vec<&File> {
        let mut folders = Vec::new();
        let mut next = file.parent;
        while let Some(folder) = next.and_then(|id| self.0.get(&id)) {
            folders.push(folder);
            next = folder.parent;
        }
        folders.reverse();
        folders
    }

    /// Subtitle files that sit next to a file and start with its name.
    pub fn subtitles(&self, file: &File) -> Vec<&File> {
        let Some(folder) = file.parent else {
            return Vec::new();
        };
        self.children(folder)
            .into_iter()
            .filter(|other| other.extension() == Some("srt") && other.name.starts_with(file.stem()))
            .collect()
    }

    pub fn next_file(&self, file: &File, file_type: &str) -> Option<&File> {
        self.children(file.parent?)
            .into_iter()
            .skip_while(|other| other.id != file.id)
            .skip(1)
            .find(|other| other.file_type() == file_type)
    }

    pub fn set_start_from(&mut self, id: u64, seconds: u64) {
        if let Some(File {
            kind: Kind::Video { start_from },
            ..
        }) = self.0.get_mut(&id)
        {
            *start_from = seconds;
        }
    }

    pub fn mark_accessed(&mut self, id: u64, now: Timestamp) {
        if let Some(file) = self.0.get_mut(&id) {
            file.first_accessed_at
                .get_or_insert_with(|| now.strftime("%Y-%m-%dT%H:%M:%S").to_string());
        }
    }
}

pub fn any_file<'a>(state: &'a State, call: &Call<'_>) -> Result<&'a File, ApiError> {
    let id = call.path.id.unwrap_or(ROOT);
    state
        .files
        .get(id)
        .ok_or_else(|| ApiError::about_file(404, "FileNotFound", "File not found.", id))
}

pub fn content_file<'a>(state: &'a State, call: &Call<'_>) -> Result<&'a File, ApiError> {
    let file = any_file(state, call)?;
    if file.kind == Kind::Folder {
        let message = "The ID does not belong to a file.";
        return Err(ApiError::about_file(400, "NotFile", message, file.id));
    }
    Ok(file)
}

fn list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let parent = call
        .query
        .get("parent_id")
        .and_then(|value| value.parse().ok())
        .map_or(state.files.get(ROOT), |id| state.files.get(id))
        .ok_or_else(ApiError::not_found)?;
    let mut body = page(state, call, parent.id, 0);
    body["parent"] = parent_json(state, call, parent);
    if parent.kind == Kind::Folder {
        body["total"] = json!(state.files.children(parent.id).len());
    }
    if call.flag("breadcrumbs") {
        body["breadcrumbs"] = state
            .files
            .ancestors(parent)
            .into_iter()
            .map(|folder| json!([folder.id, folder.name]))
            .collect();
    }
    ok(body)
}

fn list_continue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let (folder, start) = call
        .form
        .get("cursor")
        .and_then(|cursor| cursor.strip_prefix("putemu-"))
        .and_then(|cursor| cursor.split_once('-'))
        .and_then(|(folder, start)| Some((folder.parse().ok()?, start.parse().ok()?)))
        .ok_or_else(|| ApiError::not_understood(400, "BadRequest"))?;
    ok(page(state, call, folder, start))
}

fn next(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = any_file(state, call)?;
    let file_type = call
        .query
        .get("file_type")
        .ok_or_else(|| ApiError::invalid_value("file_type"))?;
    let next = state
        .files
        .next_file(file, file_type)
        .ok_or_else(ApiError::not_found)?;
    let next = json!({ "id": next.id, "name": next.name, "parent_id": next.parent });
    ok(json!({ "next_file": next }))
}

fn frame(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Content {
        content_type: "image/jpeg",
        bytes: media::FRAME,
        name: None,
    })
}

pub fn icon(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Content {
        content_type: "image/png",
        bytes: media::ICON,
        name: None,
    })
}

fn page_size(call: &Call<'_>) -> usize {
    call.query
        .get("per_page")
        .or_else(|| call.form.get("per_page"))
        .and_then(|value| value.parse().ok())
        .filter(|size| *size > 0)
        .unwrap_or(DEFAULT_PAGE)
}

fn page(state: &State, call: &Call<'_>, folder: u64, start: usize) -> Value {
    let children = state.files.children(folder);
    let end = start.saturating_add(page_size(call));
    let cursor = (end < children.len()).then(|| format!("putemu-{folder}-{end}"));
    let files: Vec<_> = children
        .into_iter()
        .skip(start)
        .take(end - start)
        .map(|file| Value::Object(file_json(state, call, file)))
        .collect();
    json!({ "cursor": cursor, "files": files })
}

fn file_json(state: &State, call: &Call<'_>, file: &File) -> Map<String, Value> {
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
    put("size", json!(state.files.size(file)));
    put("updated_at", json!(file.updated_at));
    match file.kind {
        Kind::Folder => put("sort_by", json!("NAME_ASC")),
        Kind::Video { start_from } => put("start_from", json!(start_from)),
        Kind::Text { .. } => None,
    };
    json
}

fn parent_json(state: &State, call: &Call<'_>, file: &File) -> Value {
    let mut json = file_json(state, call, file);
    if !matches!(file.kind, Kind::Video { .. }) {
        return Value::Object(json);
    }
    let mut put = |name: &str, value: Value| json.insert(name.to_owned(), value);
    if call.flag("mp4_status_parent") {
        put("mp4_size", Value::Null);
        put("need_convert", json!(false));
    }
    if call.flag("stream_url_parent") {
        put(
            "stream_url",
            json!(content_url(call.base, call.setup, file.id)),
        );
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

pub fn content_type(file: &File) -> &'static str {
    match file.kind {
        Kind::Folder => "application/x-directory",
        Kind::Video { .. } => "video/mp4",
        Kind::Text { .. } => "application/x-subrip",
    }
}
