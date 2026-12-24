use serde_json::json;

use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Operation, get};
use crate::world::State;

const fn read(
    name: &'static str,
    path: &'static str,
    answer: fn(&mut State, &Call<'_>) -> Result<Reply, ApiError>,
) -> Operation {
    get(name, path, Access::Account, &[], Evidence::Live, answer)
}

pub const OPERATIONS: &[Operation] = &[
    read("friends.list", "/v2/friends/list", friends),
    read("friends.requests", "/v2/friends/waiting-requests", requests),
    read(
        "friends.requests.count",
        "/v2/friends/waiting-requests-count",
        count_requests,
    ),
    read("sharing.files", "/v2/files/shared", shared_files),
    read("sharing.links", "/v2/public_share/list", links),
];

/// The sample account has one friend and shares nothing.
#[derive(Debug)]
pub struct Sharing {
    pub friends: Vec<&'static str>,
}

impl Sharing {
    pub fn sample() -> Self {
        Self {
            friends: vec!["kim"],
        }
    }
}

fn friends(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let friends: Vec<_> = (2..)
        .zip(&state.sharing.friends)
        .map(|(id, name)| {
            json!({
                "avatar_url": format!("{}/avatars/{name}.png", call.base),
                "has_received_files": false,
                "has_shared_files": false,
                "id": id,
                "name": name,
            })
        })
        .collect();
    ok(json!({ "total": friends.len(), "friends": friends }))
}

fn requests(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "friends": [] }))
}

fn count_requests(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "count": 0 }))
}

fn shared_files(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "shared": [] }))
}

fn links(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "public_shares": [] }))
}
