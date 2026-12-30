use std::collections::BTreeMap;

use axum::body::Bytes;
use jiff::Timestamp;
use serde_json::{Value, json};

use super::account::{MADE_UP_DATE, USER_ID};
use super::files::{Files, Kind, time_text};
use super::organize::post;
use super::playback::signed;
use crate::api::{ApiError, Call, Reply, ok};
use crate::media;
use crate::operation::{Access, Evidence, Operation, OptionKind, get};
use crate::world::State;

const DEFAULT_PAGE: usize = 33;

pub const OPERATIONS: &[Operation] = &[
    get(
        "history.list",
        "/v2/events/list",
        Access::Account,
        &[
            ("before", OptionKind::Number),
            ("per_page", OptionKind::Number),
        ],
        Evidence::Live,
        list,
    ),
    get(
        "history.torrent",
        "/v2/events/{id}/torrent",
        Access::Download,
        &[],
        Evidence::Documented,
        torrent,
    ),
    post(
        "history.clear",
        "/v2/events/delete",
        &[],
        &[],
        Evidence::Assumed,
        clear,
    ),
    post(
        "history.delete",
        "/v2/events/delete/{id}",
        &[],
        &[],
        Evidence::Assumed,
        delete,
    ),
];

/// Lists the newest event first, even when a test turns the clock back.
#[derive(Debug, Default)]
pub struct History {
    events: BTreeMap<u64, Event>,
    /// A client can still have a page ending at a deleted event.
    last_id: u64,
}

#[derive(Debug)]
struct Event {
    file: u64,
    name: String,
    created_at: String,
    source: Source,
}

#[derive(Debug)]
enum Source {
    Friend(String),
    Link(String),
    UploadedTorrent(Bytes),
}

impl History {
    /// Every video came from a transfer or from a friend.
    pub fn of(files: &Files) -> Self {
        let videos = files
            .all()
            .filter(|file| matches!(file.kind, Kind::Video { .. }));
        let mut history = Self::default();
        for file in videos {
            let source = match &file.shared_by {
                Some(friend) => Source::Friend(friend.clone()),
                None => Source::Link("https://example.com/made-up".to_owned()),
            };
            history.add(Event {
                file: file.id,
                name: file.name.clone(),
                created_at: MADE_UP_DATE.to_owned(),
                source,
            });
        }
        history
    }

    fn add(&mut self, event: Event) {
        self.last_id += 1;
        self.events.insert(self.last_id, event);
    }

    pub fn completed(
        &mut self,
        file: u64,
        name: &str,
        link: &str,
        torrent: Option<Bytes>,
        at: Timestamp,
    ) {
        self.add(Event {
            file,
            name: name.to_owned(),
            created_at: time_text(at),
            source: match torrent {
                Some(bytes) => Source::UploadedTorrent(bytes),
                None => Source::Link(link.to_owned()),
            },
        });
    }

    pub fn stored(&self) -> usize {
        self.events
            .values()
            .filter_map(Event::torrent)
            .map(Bytes::len)
            .sum()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}

impl Event {
    fn torrent(&self) -> Option<&Bytes> {
        match &self.source {
            Source::UploadedTorrent(bytes) => Some(bytes),
            _ => None,
        }
    }

    fn json(&self, id: u64, call: &Call<'_>) -> Value {
        let source = match &self.source {
            Source::Friend(friend) => {
                return json!({
                    "created_at": self.created_at,
                    "file_id": self.file,
                    "file_name": self.name,
                    "file_size": media::VIDEO.len(),
                    "id": id,
                    "sharing_user_name": friend,
                    "type": "file_shared",
                    "user_id": USER_ID,
                });
            }
            Source::Link(link) => link,
            Source::UploadedTorrent(_) => &signed(call, &format!("/v2/events/{id}/torrent")),
        };
        json!({
            "created_at": self.created_at,
            "file_id": self.file,
            "id": id,
            "source": source,
            "transfer_name": self.name,
            "transfer_size": media::VIDEO.len(),
            "type": "transfer_completed",
            "user_id": USER_ID,
        })
    }
}

fn list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let number = |name: &str| call.query.get(name).and_then(|value| value.parse().ok());
    let before = number("before").unwrap_or(u64::MAX);
    let size = number("per_page").map_or(DEFAULT_PAGE, |size| size as usize);
    let mut older = state.history.events.range(..before).rev();
    let events: Vec<_> = older
        .by_ref()
        .take(size)
        .map(|(&id, event)| event.json(id, call))
        .collect();
    let has_more = older.next().is_some();
    ok(json!({ "events": events, "has_more": has_more }))
}

fn torrent(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = call.path.id.ok_or_else(ApiError::not_found)?;
    let event = state
        .history
        .events
        .get(&id)
        .ok_or_else(ApiError::not_found)?;
    let bytes = event.torrent().ok_or_else(ApiError::not_found)?;
    Ok(Reply::Content {
        content_type: "application/x-bittorrent",
        bytes: bytes.clone(),
        name: Some(event.name.clone()),
    })
}

fn clear(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    state.history.clear();
    ok(json!({ "success": "OK" }))
}

fn delete(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    if let Some(id) = call.path.id {
        state.history.events.remove(&id);
    }
    ok(json!({ "success": "OK" }))
}
