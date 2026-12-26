use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::files::{ROOT, any_file, time_text};
use super::organize::post;
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, get};
use crate::world::{Setup, State};

/// A made-up time.
const LINK_LIFE: SignedDuration = SignedDuration::from_hours(48);

const fn read(
    name: &'static str,
    path: &'static str,
    evidence: Evidence,
    answer: fn(&mut State, &Call<'_>) -> Result<Reply, ApiError>,
) -> Operation {
    get(name, path, Access::Account, &[], evidence, answer)
}

pub const OPERATIONS: &[Operation] = &[
    read("friends.list", "/v2/friends/list", Evidence::Live, friends),
    read(
        "friends.requests",
        "/v2/friends/waiting-requests",
        Evidence::Live,
        requests,
    ),
    read(
        "friends.requests.count",
        "/v2/friends/waiting-requests-count",
        Evidence::Live,
        count_requests,
    ),
    read(
        "sharing.files",
        "/v2/files/shared",
        Evidence::Documented,
        shared_files,
    ),
    read(
        "sharing.links",
        "/v2/public_share/list",
        Evidence::Live,
        links,
    ),
    // The public SDKs of put.io describe these two.
    post(
        "sharing.links.create",
        "/v2/public_share/{id}",
        &[],
        &[],
        Evidence::Documented,
        create_link,
    ),
    Operation {
        name: "sharing.links.revoke",
        method: Method::Delete,
        path: "/v2/public_share/{id}",
        access: Access::Account,
        query: &[],
        form: &[],
        evidence: Evidence::Documented,
        answer: revoke_link,
    },
];

/// The sample account has one friend and shares nothing.
#[derive(Debug)]
pub struct Sharing {
    pub friends: Vec<&'static str>,
    links: Vec<Link>,
    /// How many links there were, so that no later one repeats a revoked one.
    links_made: u64,
}

/// Opens one file or folder to everyone who has its token.
#[derive(Debug)]
struct Link {
    id: u64,
    file: u64,
    made_at: Timestamp,
}

impl Link {
    /// Nothing when its file is gone.
    fn json(&self, state: &State, setup: &Setup) -> Option<Value> {
        let file = state.files.get(self.file)?;
        let name = setup.token.trim_end_matches("-token");
        let ends_at = self.made_at.checked_add(LINK_LIFE);
        Some(json!({
            "created_at": time_text(self.made_at),
            "expiration_date": time_text(ends_at.unwrap_or(Timestamp::MAX)),
            "id": self.id,
            "owner": { "name": state.account.username },
            "push_token": format!("{name}-link-push-{}", self.id),
            "token": format!("{name}-link-{}", self.id),
            "user_file": {
                "file_type": file.file_type(),
                "id": file.id,
                "name": file.name,
            },
        }))
    }
}

impl Sharing {
    pub fn sample() -> Self {
        Self {
            friends: vec!["kim"],
            links: Vec::new(),
            links_made: 0,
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

/// A link that has ended stays in the list until its owner revokes it.
fn links(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let links = state.sharing.links.iter();
    let links: Vec<_> = links
        .filter_map(|link| link.json(state, call.setup))
        .collect();
    ok(json!({ "public_shares": links }))
}

/// Each request makes another link, also for the same file.
fn create_link(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let file = any_file(state, call)?.id;
    if file == ROOT {
        let message = "The root folder cannot have a link";
        return Err(ApiError::new(
            400,
            "PUBLIC_SHARE_FOLDER_ROOT_NOT_ALLOWED",
            message,
        ));
    }
    state.sharing.links_made += 1;
    let link = Link {
        id: state.sharing.links_made,
        file,
        made_at: call.now,
    };
    let body = json!({ "public_share": link.json(state, call.setup) });
    state.sharing.links.push(link);
    ok(body)
}

fn revoke_link(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let links = &mut state.sharing.links;
    let place = links.iter().position(|link| Some(link.id) == call.path.id);
    links.remove(place.ok_or_else(ApiError::not_found)?);
    ok(json!({}))
}
