use serde_json::{Value, json};

use super::account::{MADE_UP_DATE, USER_ID};
use super::organize::post;
use crate::api::{ApiError, Call, Reply, ok};
use crate::media;
use crate::operation::{Access, Evidence, Operation, OptionKind, get};
use crate::world::State;

const DEFAULT_PAGE: usize = 50;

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
    name: &'static str,
}

impl History {
    pub fn sample() -> Self {
        let event = |(id, file, name)| Event { id, file, name };
        let events = [
            (3, 1004, "Low Tide – Episode 2.mp4"),
            (2, 1003, "Low Tide – Episode 1.mp4"),
            (1, 1001, "Northbound (2019).mp4"),
        ];
        Self(events.map(event).into())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

impl Event {
    fn json(&self) -> Value {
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
