use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::files::{File, Kind, any_file, content_file};
use super::organize::{post, selected};
use crate::api::{ApiError, Call, Reply, ok};
use crate::media;
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::State;

/// These keep a test short. They say nothing about put.io.
const STARTS_AFTER: i64 = 2;
const SECONDS: i64 = 10;
/// A video whose name starts with this never gets a copy.
const FAILING_NAME: &str = "fail";
const FAILING_AT_START: &str = "fail-start";
const FAILS_AT_PERCENT: i64 = 50;

pub const OPERATIONS: &[Operation] = &[
    get(
        "files.mp4",
        "/v2/files/{id}/mp4",
        Access::Account,
        &[],
        Evidence::Documented,
        status,
    ),
    post(
        "files.mp4.start",
        "/v2/files/{id}/mp4",
        &[],
        &[],
        Evidence::Documented,
        start,
    ),
    Operation {
        name: "files.mp4.delete",
        method: Method::Delete,
        path: "/v2/files/{id}/mp4",
        access: Access::Account,
        query: &[],
        form: &[],
        evidence: Evidence::Documented,
        answer: delete,
    },
    post(
        "files.convert-mp4",
        "/v2/files/convert_mp4",
        &[],
        &[
            ("file_ids", OptionKind::Text),
            ("cursor", OptionKind::Text),
            ("exclude_ids", OptionKind::Text),
        ],
        Evidence::Documented,
        start_many,
    ),
    get(
        "mp4.queue",
        "/v2/mp4/queue",
        Access::Account,
        &[],
        Evidence::Documented,
        queue,
    ),
    get(
        "files.put-mp4-to-my-folders",
        "/v2/files/{id}/put-mp4-to-my-folders",
        Access::Account,
        &[],
        Evidence::Documented,
        save_copy,
    ),
    get(
        "files.mp4.stream",
        "/v2/files/{id}/mp4/stream",
        Access::Media,
        &[],
        Evidence::Documented,
        stream,
    ),
    get(
        "files.mp4.download",
        "/v2/files/{id}/mp4/download",
        Access::Media,
        &[],
        Evidence::Documented,
        stream,
    ),
];

/// The MP4 copies that a client asked for, by their files.
#[derive(Debug, Default)]
pub struct Conversions(BTreeMap<u64, Conversion>);

#[derive(Debug)]
struct Conversion {
    begins_at: Timestamp,
    fails: bool,
    end: Option<End>,
}

/// An end stays, also when a test turns the clock back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Completed,
    Failed,
}

impl Conversion {
    fn ends_at(&self) -> Timestamp {
        let percent = if self.fails { FAILS_AT_PERCENT } else { 100 };
        let seconds = STARTS_AFTER + SECONDS * percent / 100;
        let end = self
            .begins_at
            .checked_add(SignedDuration::from_secs(seconds));
        end.unwrap_or(Timestamp::MAX)
    }

    fn json(&self, id: u64, now: Timestamp) -> Value {
        match self.end {
            Some(End::Failed) => return json!({ "id": id, "status": "ERROR" }),
            Some(End::Completed) => {
                let size = media::VIDEO.len();
                let status = "COMPLETED";
                return json!({ "id": id, "percent_done": 100, "size": size, "status": status });
            }
            None => {}
        }
        let elapsed = now.duration_since(self.begins_at).as_millis();
        let converted = i64::try_from(elapsed).unwrap_or(0) - STARTS_AFTER * 1000;
        if converted < 0 {
            return json!({ "id": id, "status": "IN_QUEUE" });
        }
        let percent = converted / (SECONDS * 10);
        json!({ "id": id, "percent_done": percent, "status": "CONVERTING" })
    }
}

impl Conversions {
    pub fn is_completed(&self, id: u64) -> bool {
        let conversion = self.0.get(&id);
        conversion.is_some_and(|conversion| conversion.end == Some(End::Completed))
    }

    /// Does nothing for a video that already has a copy or gets one.
    fn start(&mut self, file: &File, now: Timestamp) -> bool {
        let known = self.0.get(&file.id);
        if known.is_some_and(|known| known.end != Some(End::Failed)) {
            return false;
        }
        let name = file.name.to_lowercase();
        let conversion = Conversion {
            begins_at: now,
            fails: name.starts_with(FAILING_NAME),
            end: name.starts_with(FAILING_AT_START).then_some(End::Failed),
        };
        self.0.insert(file.id, conversion);
        true
    }

    fn json(&self, id: u64, now: Timestamp) -> Value {
        let none = || json!({ "id": id, "status": "NOT_AVAILABLE" });
        self.0
            .get(&id)
            .map_or_else(none, |conversion| conversion.json(id, now))
    }

    pub fn all_json(&self, now: Timestamp) -> impl Iterator<Item = (u64, Value)> {
        let all = self.0.iter();
        all.map(move |(id, conversion)| (*id, conversion.json(*id, now)))
    }

    pub fn settle(&mut self, now: Timestamp) {
        for conversion in self.0.values_mut() {
            if conversion.end.is_none() && conversion.ends_at() <= now {
                conversion.end = Some(if conversion.fails {
                    End::Failed
                } else {
                    End::Completed
                });
            }
        }
    }
}

impl State {
    /// The video that has a copy, or the error of put.io.
    fn converted(&self, call: &Call<'_>, status: u16) -> Result<&File, ApiError> {
        let file = any_file(self, call)?;
        if self.conversions.is_completed(file.id) {
            return Ok(file);
        }
        Err(not_found(status))
    }
}

fn not_found(status: u16) -> ApiError {
    ApiError::new(status, "MP4_NOT_FOUND", "mp4 not found")
}

fn status(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = content_file(state, call)?.id;
    ok(json!({ "mp4": state.conversions.json(id, call.now) }))
}

fn start(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = content_file(state, call)?.clone();
    if !matches!(file.kind, Kind::Video { .. }) {
        let message = "Only a video can become an MP4";
        return Err(ApiError::new(400, "INVALID_MEDIA", message));
    }
    if file.needs_convert() {
        state.conversions.start(&file, call.now);
    }
    ok(json!({ "mp4": state.conversions.json(file.id, call.now) }))
}

/// Ends a conversion on its way, or deletes the copy that it made.
fn delete(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = any_file(state, call)?.id;
    let deleted = state.conversions.0.remove(&id);
    deleted.ok_or_else(|| not_found(400))?;
    ok(json!({}))
}

/// Takes the chosen videos and the ones in chosen folders, if they need a copy.
fn start_many(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let mut next = selected(state, call)?;
    let mut seen = BTreeSet::new();
    let mut count = 0;
    while let Some(id) = next.pop() {
        let Some(file) = state.files.get(id).filter(|_| seen.insert(id)) else {
            continue;
        };
        if file.kind == Kind::Folder {
            next.extend(state.files.children(id).iter().map(|file| file.id));
        } else if file.needs_convert() && state.conversions.start(file, call.now) {
            count += 1;
        }
    }
    ok(json!({ "count": count }))
}

fn queue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let active = state.conversions.0.iter();
    let active = active.filter(|(_, conversion)| conversion.end.is_none());
    let mp4s: Vec<_> = active
        .filter_map(|(id, conversion)| {
            let mut json = conversion.json(*id, call.now);
            json["name"] = json!(state.files.get(*id)?.name);
            Some(json)
        })
        .collect();
    ok(json!({ "mp4s": mp4s }))
}

/// Puts the copy next to its video.
fn save_copy(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = state.converted(call, 400)?;
    let (parent, name) = (file.parent.unwrap_or_default(), file.stem());
    let name = format!("{name}.mp4");
    state.files.create_video(parent, &name, call.now);
    ok(json!({}))
}

pub(super) fn stream(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = state.converted(call, 404)?;
    Ok(Reply::Content {
        content_type: "video/mp4",
        bytes: Bytes::from_static(media::VIDEO),
        name: Some(format!("{}.mp4", file.stem())),
    })
}
