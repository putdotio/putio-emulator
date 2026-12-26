use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use jiff::Timestamp;
use jiff::civil::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::account::MADE_UP_DATE;
use super::playback::{content_url, signed};
use crate::api::{ApiError, Call, Reply, ok};
use crate::media::{self, CLIP, Language};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Options, Values, get};
use crate::world::State;

pub const ROOT: u64 = 0;
const SHARED_WITH_YOU: i64 = -2;
/// JavaScript reads larger numbers wrong, and new files need IDs after it.
const LAST_OWN_ID: u64 = 1 << 52;
const DEFAULT_PAGE: usize = 777;
/// For a name and for a search.
pub const MADE_UP_TEXT_LIMIT: usize = 222;
const BEST_FIRST: &str = "BEST";
const TYPES: [&str; 9] = [
    "FOLDER", "FILE", "AUDIO", "VIDEO", "IMAGE", "ARCHIVE", "PDF", "TEXT", "SWF",
];
const FILE_TYPES: OptionKind = OptionKind::OneOf(&TYPES);

pub const SORTS: [&str; 12] = [
    "NAME_ASC",
    "NAME_DESC",
    "SIZE_ASC",
    "SIZE_DESC",
    "DATE_ASC",
    "DATE_DESC",
    "MODIFIED_ASC",
    "MODIFIED_DESC",
    "TYPE_ASC",
    "TYPE_DESC",
    "WATCH_ASC",
    "WATCH_DESC",
];

const LIST_OPTIONS: Options = &[
    ("parent_id", OptionKind::Integer),
    ("per_page", OptionKind::Number),
    ("file_type", OptionKind::Text),
    ("sort_by", OptionKind::OneOf(&SORTS)),
    ("breadcrumbs", OptionKind::Flag),
    ("total", OptionKind::Flag),
    ("codecs_parent", OptionKind::Flag),
    ("media_info_parent", OptionKind::Flag),
    ("media_metadata", OptionKind::Flag),
    ("media_metadata_parent", OptionKind::Flag),
    ("mp4_status", OptionKind::Flag),
    ("mp4_status_parent", OptionKind::Flag),
    ("mp4_stream_url", OptionKind::Flag),
    ("mp4_stream_url_parent", OptionKind::Flag),
    ("stream_url", OptionKind::Flag),
    ("stream_url_parent", OptionKind::Flag),
    ("video_metadata", OptionKind::Flag),
    ("video_metadata_parent", OptionKind::Flag),
    ("content_type", OptionKind::Text),
    ("hidden", OptionKind::Flag),
    ("no_cursor", OptionKind::Flag),
];

pub const OPERATIONS: &[Operation] = &[
    get(
        "files.list",
        "/v2/files/list",
        Access::Account,
        LIST_OPTIONS,
        Evidence::Live,
        list,
    ),
    get(
        "files.list.shared-with-you",
        "/v2/files/list/items-shared-with-you",
        Access::Account,
        LIST_OPTIONS,
        Evidence::Documented,
        list_shared,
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
        "files.details",
        "/v2/files/{id}",
        Access::Account,
        &[
            ("codecs", OptionKind::Flag),
            ("media_info", OptionKind::Flag),
            ("media_metadata", OptionKind::Flag),
            ("mp4_status", OptionKind::Flag),
            ("mp4_stream_url", OptionKind::Flag),
            ("start_from", OptionKind::Flag),
            ("stream_url", OptionKind::Flag),
            ("video_metadata", OptionKind::Flag),
        ],
        Evidence::Live,
        details,
    ),
    get(
        "files.search",
        "/v2/files/search",
        Access::Account,
        &[
            ("query", OptionKind::Text),
            ("per_page", OptionKind::Number),
            // put.io takes these two and finds the same files.
            ("file_type", OptionKind::Text),
            ("type", OptionKind::Text),
        ],
        Evidence::Live,
        search,
    ),
    Operation {
        name: "files.search.continue",
        method: Method::Post,
        path: "/v2/files/search/continue",
        access: Access::Account,
        query: &[("per_page", OptionKind::Number)],
        form: &[
            ("cursor", OptionKind::Text),
            ("per_page", OptionKind::Number),
        ],
        evidence: Evidence::Live,
        answer: search_continue,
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
pub struct Files {
    files: BTreeMap<u64, File>,
    trash: Vec<Trashed>,
    next_id: u64,
}

/// A deleted file with everything below it, the file itself first.
#[derive(Debug)]
pub struct Trashed {
    pub files: Vec<File>,
    pub deleted_at: Timestamp,
}

#[derive(Clone, Debug)]
pub struct File {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    pub first_accessed_at: Option<String>,
    /// A folder keeps the sort order that the account had when it was made.
    pub sort_by: Option<&'static str>,
    pub kind: Kind,
    pub content: Content,
    /// The friend that it belongs to.
    pub shared_by: Option<String>,
    /// What a subtitle file says about itself.
    pub language: Option<Language>,
}

#[derive(Clone, Debug)]
pub struct Content {
    /// A new name does not change what the bytes are.
    content_type: &'static str,
    pub bytes: Bytes,
    pub crc32: u32,
    /// Only these bytes take memory. All other files share the samples.
    is_uploaded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Video {
        start_from: u64,
    },
    Text,
    /// A file that `putemu` only keeps, with its type.
    Other(&'static str),
}

impl Kind {
    fn of_name(name: &str) -> Self {
        match content_type(name) {
            "video/mp4" | "video/x-matroska" => Self::Video { start_from: 0 },
            "application/x-subrip" | "text/plain" => Self::Text,
            "application/pdf" => Self::Other("PDF"),
            "application/zip" => Self::Other("ARCHIVE"),
            "audio/mpeg" => Self::Other("AUDIO"),
            "image/jpeg" | "image/png" => Self::Other("IMAGE"),
            _ => Self::Other("FILE"),
        }
    }
}

impl Content {
    fn sample(name: &str, bytes: &'static [u8]) -> Self {
        Self {
            content_type: content_type(name),
            crc32: crc32fast::hash(bytes),
            bytes: Bytes::from_static(bytes),
            is_uploaded: false,
        }
    }

    fn uploaded(name: &str, mut bytes: Vec<u8>) -> Self {
        bytes.shrink_to_fit();
        Self {
            content_type: content_type(name),
            crc32: crc32fast::hash(&bytes),
            bytes: bytes.into(),
            is_uploaded: true,
        }
    }

    /// Whether it is the video that `putemu` can stream.
    pub fn is_clip(&self) -> bool {
        self.bytes == media::VIDEO
    }
}

impl Trashed {
    pub fn id(&self) -> Option<u64> {
        self.files.first().map(|file| file.id)
    }

    pub fn size(&self) -> u64 {
        self.files
            .iter()
            .map(|file| file.content.bytes.len() as u64)
            .sum()
    }
}

/// The time that sorts files. Most replies show it without the fraction.
pub fn exact_time(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

fn whole_seconds(time: &str) -> &str {
    time.split_once('.').map_or(time, |(seconds, _)| seconds)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum NamePart {
    Number(u64),
    Text(String),
}

/// Puts `Episode 9` before `Episode 10`.
fn name_order(name: &str) -> Vec<NamePart> {
    let mut parts = Vec::new();
    let mut rest = name.to_lowercase();
    while let Some(first) = rest.chars().next() {
        let digits = first.is_ascii_digit();
        let end = rest.find(|sign: char| sign.is_ascii_digit() != digits);
        let next = rest.split_off(end.unwrap_or(rest.len()));
        parts.push(match rest.parse() {
            Ok(number) if digits => NamePart::Number(number),
            _ => NamePart::Text(rest),
        });
        rest = next;
    }
    parts
}

pub fn time_text(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:%S").to_string()
}

impl File {
    pub fn start_from(&self) -> u64 {
        match self.kind {
            Kind::Video { start_from } => start_from,
            _ => 0,
        }
    }

    /// Whether put.io makes an MP4 copy before it plays the video.
    pub fn needs_convert(&self) -> bool {
        matches!(self.kind, Kind::Video { .. }) && self.content_type() != "video/mp4"
    }

    pub fn file_type(&self) -> &'static str {
        match self.kind {
            Kind::Folder => "FOLDER",
            Kind::Video { .. } => "VIDEO",
            Kind::Text => "TEXT",
            Kind::Other(file_type) => file_type,
        }
    }

    pub fn text(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.content.bytes)
    }

    pub fn content_type(&self) -> &'static str {
        match self.kind {
            Kind::Folder => "application/x-directory",
            _ => self.content.content_type,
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
            _ => Some(extension(&self.name)),
        }
    }
}

/// A file that a situation describes. One with `files` is a folder.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnFile {
    id: u64,
    name: String,
    files: Option<Vec<OwnFile>>,
    created_at: Option<String>,
    updated_at: Option<String>,
    sort_by: Option<String>,
    start_from: Option<u64>,
    shared_by: Option<String>,
    text: Option<String>,
    language: Option<Language>,
}

impl OwnFile {
    fn file(&self, parent: u64) -> Result<File, String> {
        let name = &self.name;
        let mut kind = match self.files {
            Some(_) => Kind::Folder,
            None => Kind::of_name(name),
        };
        if let Kind::Video { start_from } = &mut kind {
            *start_from = self.start_from.unwrap_or(0);
        }
        let is_video = matches!(kind, Kind::Video { .. });
        for (field, is_there, fits) in [
            ("start_from", self.start_from.is_some(), is_video),
            ("sort_by", self.sort_by.is_some(), kind == Kind::Folder),
            ("text", self.text.is_some(), kind == Kind::Text),
            ("language", self.language.is_some(), kind == Kind::Text),
        ] {
            if is_there && !fits {
                return Err(format!("{name} cannot have {field}"));
            }
        }
        let sort_by = match self.sort_by.as_deref() {
            None => None,
            Some(wanted) => Some(
                SORTS
                    .into_iter()
                    .find(|known| *known == wanted)
                    .ok_or_else(|| format!("{name} cannot sort by {wanted}"))?,
            ),
        };
        let time = |time: &Option<String>| match time {
            None => Ok(MADE_UP_DATE.to_owned()),
            Some(time) => time
                .parse::<DateTime>()
                .map(|time| time.strftime("%Y-%m-%dT%H:%M:%S").to_string())
                .map_err(|_| format!("{name} has a wrong date: {time}")),
        };
        let content = match (&self.text, &kind) {
            (Some(text), _) => Content::uploaded(name, text.clone().into_bytes()),
            (None, Kind::Text) => Content::sample(name, media::SUBTITLE.as_bytes()),
            (None, Kind::Video { .. }) => Content::sample(name, media::VIDEO),
            (None, _) => Content::sample(name, &[]),
        };
        let created_at = time(&self.created_at)?;
        Ok(File {
            id: self.id,
            parent: Some(parent),
            name: name.clone(),
            updated_at: match self.updated_at {
                None => created_at.clone(),
                Some(_) => time(&self.updated_at)?,
            },
            created_at,
            first_accessed_at: None,
            sort_by,
            kind,
            content,
            shared_by: self.shared_by.clone(),
            language: self.language.clone(),
        })
    }
}

impl Files {
    pub fn sample() -> Self {
        let video = Kind::Video { start_from: 0 };
        let files = [
            (ROOT, None, "Your Files", Kind::Folder),
            (101, Some(ROOT), "Films", Kind::Folder),
            (102, Some(ROOT), "Shows", Kind::Folder),
            (103, Some(102), "Low Tide", Kind::Folder),
            (1001, Some(101), "Northbound (2019).mp4", video.clone()),
            (1002, Some(101), "Northbound (2019).en.srt", Kind::Text),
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
                sort_by: (id != ROOT).then_some("NAME_ASC"),
                content: Content::sample(
                    name,
                    match kind {
                        Kind::Video { .. } => media::VIDEO,
                        Kind::Text => media::SUBTITLE.as_bytes(),
                        _ => &[],
                    },
                ),
                kind,
                shared_by: None,
                language: None,
            };
            (id, file)
        })
        .collect();
        Self {
            files,
            trash: Vec::new(),
            next_id: 2001,
        }
    }

    /// The files of a situation in place of the sample.
    pub fn own(files: &[OwnFile]) -> Result<Self, String> {
        let mut own = Self::sample();
        own.files.retain(|id, _| *id == ROOT);
        own.add(ROOT, files)?;
        let last = own.files.keys().next_back().copied().unwrap_or(ROOT);
        own.next_id = own.next_id.max(last.saturating_add(1));
        Ok(own)
    }

    fn add(&mut self, parent: u64, files: &[OwnFile]) -> Result<(), String> {
        for own in files {
            if own.id > LAST_OWN_ID {
                return Err(format!("the ID {} is larger than {LAST_OWN_ID}", own.id));
            }
            let file = own.file(parent)?;
            if self.files.insert(own.id, file).is_some() {
                return Err(format!("two files have the ID {}", own.id));
            }
            self.add(own.id, own.files.as_deref().unwrap_or_default())?;
        }
        Ok(())
    }

    pub fn get(&self, id: u64) -> Option<&File> {
        self.files.get(&id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut File> {
        self.files.get_mut(&id)
    }

    pub fn all(&self) -> impl Iterator<Item = &File> {
        self.files.values()
    }

    pub fn create_folder(
        &mut self,
        parent: u64,
        name: &str,
        sort_by: Option<&'static str>,
        now: Timestamp,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let file = File {
            id,
            parent: Some(parent),
            name: name.to_owned(),
            created_at: exact_time(now),
            updated_at: exact_time(now),
            first_accessed_at: None,
            sort_by,
            kind: Kind::Folder,
            content: Content::sample(name, &[]),
            shared_by: None,
            language: None,
        };
        self.files.insert(id, file);
        id
    }

    /// Makes a file of uploaded bytes. A taken name gets a code, like after a restore.
    pub fn create(&mut self, parent: u64, name: &str, bytes: Vec<u8>, now: Timestamp) -> u64 {
        let id = self.create_folder(parent, name, None, now);
        if let Some(file) = self.files.get_mut(&id) {
            file.kind = Kind::of_name(name);
            file.content = Content::uploaded(name, bytes);
        }
        self.make_name_free(id, now);
        id
    }

    /// Makes a file with the sample video, for a transfer that ended.
    pub fn create_video(&mut self, parent: u64, name: &str, now: Timestamp) -> u64 {
        let id = self.create(parent, name, Vec::new(), now);
        if let Some(file) = self.files.get_mut(&id) {
            file.content = Content::sample(name, media::VIDEO);
        }
        id
    }

    /// The memory that uploaded files take, also in the trash.
    pub fn stored(&self) -> usize {
        let trashed = self.trash.iter().flat_map(|entry| &entry.files);
        let files = self.files.values().chain(trashed);
        let uploaded = files.filter(|file| file.content.is_uploaded);
        uploaded.map(|file| file.content.bytes.len()).sum()
    }

    /// Takes a file out, with everything below it.
    pub fn remove(&mut self, id: u64) -> Vec<File> {
        let mut removed = Vec::new();
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            next.extend(self.children(id).iter().map(|file| file.id));
            removed.extend(self.files.remove(&id));
        }
        removed
    }

    pub fn trash(&self) -> &[Trashed] {
        &self.trash
    }

    pub fn move_to_trash(&mut self, id: u64, now: Timestamp) {
        let files = self.remove(id);
        self.trash.push(Trashed {
            files,
            deleted_at: now,
        });
    }

    pub fn empty_trash(&mut self) {
        self.trash.clear();
    }

    /// Takes one entry out of the trash.
    pub fn take_trashed(&mut self, id: u64) -> Option<Trashed> {
        let index = self.trash.iter().position(|entry| entry.id() == Some(id))?;
        Some(self.trash.remove(index))
    }

    /// Puts files back where they were, or into the root when that is gone.
    pub fn restore(&mut self, entries: Vec<Trashed>, now: Timestamp) {
        let tops: Vec<_> = entries.iter().filter_map(Trashed::id).collect();
        let files = entries.into_iter().flat_map(|entry| entry.files);
        self.files.extend(files.map(|file| (file.id, file)));
        for id in tops {
            let parent = self.get(id).and_then(|file| file.parent);
            let is_gone = parent.is_none_or(|parent| self.get(parent).is_none());
            if let Some(file) = self.files.get_mut(&id).filter(|_| is_gone) {
                file.parent = Some(ROOT);
            }
            self.make_name_free(id, now);
        }
    }

    fn make_name_free(&mut self, id: u64, now: Timestamp) {
        let Some(file) = self.get(id) else {
            return;
        };
        let siblings = self
            .all()
            .filter(|other| other.parent == file.parent && other.id != id);
        let taken: BTreeSet<_> = siblings.map(|other| other.name.to_lowercase()).collect();
        let with_code = |number: u64| {
            let code = format!("{:08x}", crc32fast::hash(&(id + number).to_le_bytes()));
            match file.extension().filter(|extension| !extension.is_empty()) {
                Some(extension) => format!("{} {code}.{extension}", file.stem()),
                None => format!("{} {code}", file.name),
            }
        };
        let mut name = file.name.clone();
        let mut codes = (0..).map(with_code);
        while taken.contains(&name.to_lowercase()) {
            name = codes.next().unwrap_or_default();
        }
        if let Some(file) = self.files.get_mut(&id).filter(|file| file.name != name) {
            file.name = name;
            file.updated_at = exact_time(now);
        }
    }

    pub fn children(&self, folder: u64) -> Vec<&File> {
        let mut files: Vec<_> = self
            .all()
            .filter(|file| file.parent == Some(folder))
            .collect();
        self.sort(&mut files, "NAME_ASC");
        files
    }

    pub fn sort(&self, files: &mut [&File], sort_by: &str) {
        let (field, direction) = sort_by.split_once('_').unwrap_or((sort_by, "ASC"));
        files.sort_by_cached_key(|file| file.name.to_lowercase());
        if field == "WATCH" {
            files.sort_by_key(|file| file.kind == Kind::Folder);
        }
        let descending = direction == "DESC";
        files.sort_by(|a, b| {
            let order = match field {
                "NAME" => name_order(&a.name).cmp(&name_order(&b.name)),
                "SIZE" => self.size(a).cmp(&self.size(b)),
                "DATE" => a.created_at.cmp(&b.created_at),
                "MODIFIED" => a.updated_at.cmp(&b.updated_at),
                BEST_FIRST => a.name.len().cmp(&b.name.len()),
                "TYPE" => a.file_type().cmp(b.file_type()),
                _ if a.kind == Kind::Folder || b.kind == Kind::Folder => Ordering::Equal,
                _ => a.start_from().cmp(&b.start_from()),
            };
            if descending { order.reverse() } else { order }
        });
    }

    /// The size of a file, or of everything below a folder.
    pub fn size(&self, file: &File) -> u64 {
        let mut size = 0;
        let mut next = vec![file];
        while let Some(file) = next.pop() {
            match file.kind {
                Kind::Folder => next.extend(self.children(file.id)),
                _ => size += file.content.bytes.len() as u64,
            }
        }
        size
    }

    /// The folders above a file, from the root down.
    pub fn ancestors(&self, file: &File) -> Vec<&File> {
        let mut folders = Vec::new();
        let mut next = file.parent;
        while let Some(folder) = next.and_then(|id| self.get(id)) {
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
            .filter(|other| {
                other.kind == Kind::Text
                    && other.extension() == Some("srt")
                    && other.name.starts_with(file.stem())
            })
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
        }) = self.files.get_mut(&id)
        {
            *start_from = seconds;
        }
    }

    pub fn clear_positions(&mut self) {
        let trashed = self.trash.iter_mut().flat_map(|entry| &mut entry.files);
        for file in self.files.values_mut().chain(trashed) {
            if let Kind::Video { start_from } = &mut file.kind {
                *start_from = 0;
            }
        }
    }

    pub fn mark_accessed(&mut self, id: u64, now: Timestamp) {
        if let Some(file) = self.files.get_mut(&id) {
            file.first_accessed_at.get_or_insert_with(|| time_text(now));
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

fn details(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = call.path.id.unwrap_or(ROOT);
    let file = state.files.get(id).ok_or_else(ApiError::not_found)?;
    ok(json!({ "file": detailed_json(state, call, file, "") }))
}

/// The folder that a list is for. The root also stands for one that is no number.
pub fn listed_folder(query: &Values) -> i128 {
    let folder = query.get("parent_id").and_then(|id| id.parse().ok());
    folder.unwrap_or(ROOT.into())
}

fn list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let folder = listed_folder(&call.query);
    if folder == i128::from(SHARED_WITH_YOU) {
        return list_shared(state, call);
    }
    if folder < 0 {
        return Err(ApiError::unknown(format!("putemu has no folder {folder}")));
    }
    let parent = u64::try_from(folder)
        .ok()
        .and_then(|id| state.files.get(id))
        .ok_or_else(ApiError::not_found)?;
    let sort_by = call.query.get("sort_by").cloned();
    let listing = Listing {
        start: 0,
        size: page_size(call).unwrap_or(DEFAULT_PAGE),
        sort_by: sort_by.unwrap_or_else(|| folder_sort(state, parent).to_owned()),
        types: file_types(call)?,
        content_type: call.query.get("content_type").cloned().unwrap_or_default(),
        source: Source::Folder(parent.id),
    };
    let mut body = page(state, call, &listing);
    if call.flag("no_cursor") {
        body["cursor"] = Value::Null;
    }
    body["parent"] = detailed_json(state, call, parent, "_parent");
    if parent.kind == Kind::Folder {
        body["total"] = json!(listing.files(state).len());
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

/// Only a situation has files that a friend shared.
fn list_shared(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let root = state.files.get(ROOT).ok_or_else(ApiError::not_found)?;
    let sort_by = call.query.get("sort_by");
    let listing = Listing {
        start: 0,
        size: page_size(call).unwrap_or(DEFAULT_PAGE),
        sort_by: sort_by.map_or_else(|| "NAME_ASC".to_owned(), Clone::clone),
        types: file_types(call)?,
        content_type: call.query.get("content_type").cloned().unwrap_or_default(),
        source: Source::Shared,
    };
    let mut parent = file_json(state, call.base, root);
    parent.insert("id".to_owned(), json!(SHARED_WITH_YOU));
    parent.insert("name".to_owned(), json!("Items shared with you"));
    parent.insert("parent_id".to_owned(), json!(ROOT));
    parent.insert("folder_type".to_owned(), json!("SHARED_ROOT"));
    let mut body = page(state, call, &listing);
    if call.flag("no_cursor") {
        body["cursor"] = Value::Null;
    }
    body["parent"] = json!(parent);
    body["total"] = json!(listing.files(state).len());
    if call.flag("breadcrumbs") {
        body["breadcrumbs"] = json!([[ROOT, root.name]]);
    }
    ok(body)
}

fn list_continue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let listing = Listing::of_request(call)?;
    ok(page(state, call, &listing))
}

fn search(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let text = call.query.get("query").cloned().unwrap_or_default();
    if text.len() > MADE_UP_TEXT_LIMIT {
        let message = "The search text is too long";
        return Err(ApiError::new(400, "SEARCH_TOO_LONG_QUERY", message));
    }
    let listing = Listing {
        start: 0,
        size: page_size(call).unwrap_or(DEFAULT_PAGE),
        sort_by: BEST_FIRST.to_owned(),
        types: String::new(),
        content_type: String::new(),
        source: Source::Search(text),
    };
    found(state, call, &listing)
}

fn search_continue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let listing = Listing::of_request(call)?;
    found(state, call, &listing)
}

pub(crate) fn file_types(call: &Call<'_>) -> Result<String, ApiError> {
    let types = call.query.get("file_type").cloned().unwrap_or_default();
    let known = |kind: &str| TYPES.contains(&kind);
    if types.is_empty() || types.split(',').all(known) {
        Ok(types)
    } else {
        Err(ApiError::invalid_value("file_type"))
    }
}

fn found(state: &State, call: &Call<'_>, listing: &Listing) -> Result<Reply, ApiError> {
    let mut body = page(state, call, listing);
    body["total"] = json!(listing.files(state).len());
    ok(body)
}

/// One view of the files. A cursor is the text of it, so `putemu` keeps no list.
#[derive(Debug, PartialEq, Eq)]
pub struct Listing {
    start: usize,
    size: usize,
    sort_by: String,
    types: String,
    content_type: String,
    source: Source,
}

#[derive(Debug, PartialEq, Eq)]
enum Source {
    Folder(u64),
    Shared,
    Search(String),
}

impl Listing {
    fn cursor(&self, start: usize) -> String {
        let (name, value) = match &self.source {
            Source::Folder(id) => ("folder", id.to_string()),
            Source::Shared => ("shared", String::new()),
            Source::Search(text) => ("search", text.clone()),
        };
        let Self {
            size,
            sort_by,
            types,
            content_type,
            ..
        } = self;
        format!("putemu:{start}:{size}:{sort_by}:{types}:{content_type}:{name}:{value}")
    }

    pub fn of_cursor(cursor: &str) -> Option<Self> {
        let mut parts = cursor.strip_prefix("putemu:")?.splitn(7, ':');
        let mut next = || parts.next();
        Some(Self {
            start: next()?.parse().ok()?,
            size: next()?.parse().ok()?,
            sort_by: next()?.to_owned(),
            types: next()?.to_owned(),
            content_type: next()?.to_owned(),
            source: match (next()?, next()?) {
                ("folder", id) => Source::Folder(id.parse().ok()?),
                ("shared", _) => Source::Shared,
                ("search", text) => Source::Search(text.to_owned()),
                _ => return None,
            },
        })
    }

    fn of_request(call: &Call<'_>) -> Result<Self, ApiError> {
        let cursor = call.form.get("cursor").map(String::as_str);
        let mut listing = cursor
            .and_then(Self::of_cursor)
            .ok_or_else(|| ApiError::not_understood(400, "BadRequest"))?;
        listing.size = page_size(call).unwrap_or(listing.size);
        Ok(listing)
    }

    pub fn files<'a>(&self, state: &'a State) -> Vec<&'a File> {
        let mut files: Vec<_> = state
            .files
            .all()
            .filter(|file| match &self.source {
                Source::Folder(id) => file.parent == Some(*id),
                Source::Shared => file.shared_by.is_some(),
                Source::Search(text) => {
                    let name = file.stem().to_lowercase();
                    let names: Vec<_> = name.split(|sign: char| !sign.is_alphanumeric()).collect();
                    file.id != ROOT
                        && text
                            .to_lowercase()
                            .split_whitespace()
                            .all(|word| names.iter().any(|name| name.starts_with(word)))
                }
            })
            .filter(|file| {
                self.types.is_empty() || self.types.split(',').any(|kind| kind == file.file_type())
            })
            .filter(|file| self.content_type.is_empty() || self.content_type == file.content_type())
            .collect();
        state.files.sort(&mut files, &self.sort_by);
        files
    }
}

pub fn account_sort(state: &State) -> &'static str {
    let wanted = state.account.settings.get("sort_by");
    let known = |sort: &&str| wanted.and_then(Value::as_str) == Some(*sort);
    SORTS.into_iter().find(known).unwrap_or("NAME_ASC")
}

fn folder_sort(state: &State, folder: &File) -> &'static str {
    folder.sort_by.unwrap_or_else(|| account_sort(state))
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
        bytes: Bytes::from_static(media::FRAME),
        name: None,
    })
}

pub fn icon(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Content {
        content_type: "image/png",
        bytes: Bytes::from_static(media::ICON),
        name: None,
    })
}

pub fn page_size(call: &Call<'_>) -> Option<usize> {
    call.query
        .get("per_page")
        .or_else(|| call.form.get("per_page"))
        .and_then(|value| value.parse().ok())
        .filter(|size| *size > 0)
}

fn page(state: &State, call: &Call<'_>, listing: &Listing) -> Value {
    let all = listing.files(state);
    let end = listing.start.saturating_add(listing.size);
    let cursor = (end < all.len()).then(|| listing.cursor(end));
    let files: Vec<_> = all
        .into_iter()
        .skip(listing.start)
        .take(listing.size)
        .map(|file| {
            let mut json = detailed_json(state, call, file, "");
            if matches!(listing.source, Source::Search(_)) {
                json["sender_name"] = json!(state.account.username);
            }
            json
        })
        .collect();
    json!({ "cursor": cursor, "files": files })
}

pub fn file_json(state: &State, base: &str, file: &File) -> Map<String, Value> {
    let (icon, screenshot) = match file.kind {
        Kind::Folder => (format!("{base}/images/file_types/folder.png"), None),
        Kind::Text | Kind::Other(_) => {
            let name = file.file_type().to_lowercase();
            (format!("{base}/images/file_types/{name}.png"), None)
        }
        Kind::Video { .. } => (
            format!("{base}/thumbnails/thumbnail-{}.jpg", file.id),
            Some(format!("{base}/screenshots/screenshot-{}.jpg", file.id)),
        ),
    };
    let crc32 = (file.kind != Kind::Folder).then(|| format!("{:08x}", file.content.crc32));
    let mut json = Map::new();
    let mut put = |name: &str, value: Value| json.insert(name.to_owned(), value);
    put("content_type", json!(file.content_type()));
    put("crc32", json!(crc32));
    put("created_at", json!(whole_seconds(&file.created_at)));
    put("extension", json!(file.extension()));
    put("file_type", json!(file.file_type()));
    put("first_accessed_at", json!(file.first_accessed_at));
    put("folder_type", json!("REGULAR"));
    put("icon", json!(icon));
    put("id", json!(file.id));
    put("is_hidden", json!(false));
    put(
        "is_mp4_available",
        json!(state.conversions.is_completed(file.id)),
    );
    put("is_shared", json!(file.shared_by.is_some()));
    put("name", json!(file.name));
    put("opensubtitles_hash", Value::Null);
    put("parent_id", json!(file.parent));
    put("screenshot", json!(screenshot));
    put("sha1", json!(""));
    put("size", json!(state.files.size(file)));
    put("updated_at", json!(whole_seconds(&file.updated_at)));
    match file.kind {
        Kind::Folder => put("sort_by", json!(folder_sort(state, file))),
        Kind::Video { start_from } => put("start_from", json!(start_from)),
        Kind::Text | Kind::Other(_) => None,
    };
    json
}

/// A reply about a file that is new has its exact times.
pub fn new_file_json(state: &State, call: &Call<'_>, file: &File) -> Map<String, Value> {
    let mut json = file_json(state, call.base, file);
    json.insert("created_at".to_owned(), json!(file.created_at));
    json.insert("updated_at".to_owned(), json!(file.updated_at));
    json
}

/// The file with the parts that flags ask for. A list names the flags of its
/// folder with `suffix`.
pub(crate) fn detailed_json(state: &State, call: &Call<'_>, file: &File, suffix: &str) -> Value {
    let mut json = file_json(state, call.base, file);
    if !matches!(file.kind, Kind::Video { .. }) {
        return Value::Object(json);
    }
    let has_mp4 = state.conversions.is_completed(file.id);
    let asked = |name: &str| call.flag(&format!("{name}{suffix}"));
    let mut put = |name: &str, value: Value| json.insert(name.to_owned(), value);
    if asked("mp4_status") || (suffix.is_empty() && asked("mp4_stream_url")) {
        put("mp4_size", json!(has_mp4.then_some(media::VIDEO.len())));
        put("need_convert", json!(file.needs_convert()));
    }
    if has_mp4 && (asked("mp4_stream_url") || (!suffix.is_empty() && asked("mp4_status"))) {
        let url = signed(call, &format!("/v2/files/{}/mp4/stream", file.id));
        put("mp4_stream_url", json!(url));
    }
    if asked("stream_url") {
        put(
            "stream_url",
            json!(content_url(call.base, call.setup, file.id)),
        );
    }
    if asked("media_metadata") {
        put("media_metadata", video_metadata(file));
    } else if asked("video_metadata") {
        put("video_metadata", video_metadata(file));
    }
    if asked("codecs") && file.content.is_clip() {
        let codecs = "video/mp4; codecs=\"avc1.64001F, mp4a.40.2\"";
        put("content_type_and_codecs", json!(codecs));
    }
    if asked("media_info") {
        put("media_info", media_info(file));
    }
    Value::Object(json)
}

/// `putemu` knows only its own clip. It says nothing about other videos.
fn video_metadata(file: &File) -> Value {
    if !file.content.is_clip() {
        return Value::Null;
    }
    json!({
        "aspect_ratio": 640.0 / 360.0,
        "codec": "h264",
        "duration": CLIP.seconds,
        "height": 360,
        "width": 640,
    })
}

fn media_info(file: &File) -> Value {
    if !file.content.is_clip() {
        return Value::Null;
    }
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

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, extension)| extension)
}

fn content_type(name: &str) -> &'static str {
    match extension(name).to_lowercase().as_str() {
        "jpeg" | "jpg" => "image/jpeg",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "srt" => "application/x-subrip",
        "txt" => "text/plain",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_folders_have_a_size() {
        let size = || {
            let mut files = Files::sample();
            let mut folder = ROOT;
            for _ in 0..2000 {
                folder = files.create_folder(folder, "Deep", None, Timestamp::UNIX_EPOCH);
            }
            let before = files.size(files.get(ROOT).unwrap());
            files.create(folder, "a.txt", b"12345".to_vec(), Timestamp::UNIX_EPOCH);
            assert_eq!(files.size(files.get(ROOT).unwrap()), before + 5);
        };
        let small = std::thread::Builder::new().stack_size(64 * 1024);
        small.spawn(size).unwrap().join().unwrap();
    }
}
