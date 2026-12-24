use serde_json::{Value, json};

use super::account::{MADE_UP_DATE, USER_ID};
use super::files::{Files, Kind};
use super::organize::post;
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

/// What happened, the newest first.
#[derive(Debug)]
pub struct History(Vec<Event>);

#[derive(Debug)]
struct Event {
    id: u64,
    file: u64,
    name: String,
    shared_by: Option<String>,
}

impl History {
    /// Every video came from a transfer or from a friend.
    pub fn of(files: &Files) -> Self {
        let videos = files
            .all()
            .filter(|file| matches!(file.kind, Kind::Video { .. }));
        let events = (1..).zip(videos).map(|(id, file)| Event {
            id,
            file: file.id,
            name: file.name.clone(),
            shared_by: file.shared_by.clone(),
        });
        let mut events: Vec<_> = events.collect();
        events.reverse();
        Self(events)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

impl Event {
    fn json(&self) -> Value {
        if let Some(friend) = &self.shared_by {
            return json!({
                "created_at": MADE_UP_DATE,
                "file_id": self.file,
                "file_name": self.name,
                "file_size": media::VIDEO.len(),
                "id": self.id,
                "sharing_user_name": friend,
                "type": "file_shared",
                "user_id": USER_ID,
            });
        }
        json!({
            "created_at": MADE_UP_DATE,
            "file_id": self.file,
            "id": self.id,
            "source": "https://example.com/made-up",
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
    let older = || state.history.0.iter().filter(|event| event.id < before);
    let events: Vec<_> = older().take(size).map(Event::json).collect();
    let has_more = older().count() > events.len();
    ok(json!({ "events": events, "has_more": has_more }))
}

fn clear(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    state.history.clear();
    ok(json!({ "success": "OK" }))
}

fn delete(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state
        .history
        .0
        .retain(|event| Some(event.id) != call.path.id);
    ok(json!({ "success": "OK" }))
}
