use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::auth::Session;
use super::files::{
    File, Kind, ROOT, SORTS, account_sort, any_file, detailed_json, file_json, file_types,
    time_text,
};
use super::organize::post;
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Options, get};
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

const GUEST_LIST: Options = &[
    ("parent_id", OptionKind::Integer),
    ("sort_by", OptionKind::OneOf(&SORTS)),
    ("file_type", OptionKind::Text),
    ("breadcrumbs", OptionKind::Flag),
    ("codecs_parent", OptionKind::Flag),
    ("media_info_parent", OptionKind::Flag),
    ("mp4_status_parent", OptionKind::Flag),
    ("video_metadata_parent", OptionKind::Flag),
    ("stream_url_parent", OptionKind::Flag),
];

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
        "sharing.shared-with-v2",
        "/v2/files/{id}/shared-with-v2",
        Evidence::Live,
        shared_with,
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
    get(
        "sharing.public",
        "/v2/public_share",
        Access::Guest,
        &[("id", OptionKind::Text)],
        Evidence::Assumed,
        public_share,
    ),
    get(
        "sharing.public.files",
        "/v2/public_share/files/list",
        Access::Guest,
        GUEST_LIST,
        Evidence::Assumed,
        guest_list,
    ),
    get(
        "sharing.public.url",
        "/v2/public_share/files/{id}/url",
        Access::Guest,
        &[],
        Evidence::Assumed,
        guest_url,
    ),
    get(
        "sharing.public.stream",
        "/v2/public_share/files/{id}/stream",
        Access::Guest,
        &[],
        Evidence::Assumed,
        guest_stream,
    ),
    get(
        "sharing.public.mp4",
        "/v2/public_share/files/{id}/mp4/stream",
        Access::Guest,
        &[],
        Evidence::Assumed,
        guest_mp4,
    ),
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
    fn ends_at(&self) -> Timestamp {
        self.made_at
            .checked_add(LINK_LIFE)
            .unwrap_or(Timestamp::MAX)
    }

    fn token(&self, setup: &Setup) -> String {
        let name = setup.token.trim_end_matches("-token");
        format!("{name}-link-{}", self.id)
    }

    /// Nothing when its file is gone.
    fn json(&self, state: &State, setup: &Setup) -> Option<Value> {
        let file = state.files.get(self.file)?;
        Some(json!({
            "created_at": time_text(self.made_at),
            "expiration_date": time_text(self.ends_at()),
            "id": self.id,
            "owner": { "name": state.account.username },
            "push_token": format!(
                "{}-link-push-{}",
                setup.token.trim_end_matches("-token"),
                self.id
            ),
            "token": self.token(setup),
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

impl State {
    pub fn guest(&self, setup: &Setup, token: &str, now: Timestamp) -> Option<Session> {
        let link = self
            .sharing
            .links
            .iter()
            .find(|link| link.token(setup) == token)?;
        self.files.get(link.file)?;
        (now < link.ends_at()).then_some(Session::Guest { link: link.id })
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

fn shared_with(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = call.path.id.unwrap_or(ROOT);
    let file = state.files.get(id).ok_or_else(ApiError::not_found)?;
    let mut path = state.files.ancestors(file);
    path.push(file);
    if file.id == ROOT || file.kind != Kind::Folder || path.iter().any(|f| f.shared_by.is_some()) {
        return Err(ApiError::unknown(
            "putemu only knows shared-with-v2 for owned folders below the root".to_owned(),
        ));
    }
    ok(json!({ "share_type": "friends", "shares": [] }))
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

fn public_share(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let link = guest_link(state, call)?;
    let share = link
        .json(state, call.setup)
        .ok_or_else(ApiError::not_found)?;
    ok(json!({ "public_share": share }))
}

fn guest_list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let link = guest_link(state, call)?;
    let parent_id = match call.query.get("parent_id") {
        None => link.file,
        Some(text) => text.parse::<u64>().map_err(|_| ApiError::not_found())?,
    };
    let parent = shared_file(state, link.file, parent_id).ok_or_else(ApiError::not_found)?;
    let sort_by = call.query.get("sort_by").map_or_else(
        || parent.sort_by.unwrap_or_else(|| account_sort(state)),
        String::as_str,
    );
    let types = file_types(call)?;
    let mut children = state.files.children(parent.id);
    children
        .retain(|file| types.is_empty() || types.split(',').any(|kind| kind == file.file_type()));
    state.files.sort(&mut children, sort_by);
    let files: Vec<_> = children
        .into_iter()
        .map(|file| file_json(state, call.base, file))
        .collect();
    let mut body = json!({
        "cursor": null,
        "files": files,
        "total": files.len(),
        "parent": guest_parent_json(state, call, link, parent),
    });
    if call.flag("breadcrumbs") {
        body["breadcrumbs"] = json!(breadcrumbs(state, link.file, parent));
    }
    ok(body)
}

fn guest_url(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let (link, file) = guest_content(state, call)?;
    ok(json!({ "url": guest_stream_url(call, link, file.id, "stream") }))
}

fn guest_mp4(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    guest_content(state, call)?;
    super::conversions::stream(state, call)
}

fn guest_stream(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let (_, file) = guest_content(state, call)?;
    Ok(Reply::Content {
        content_type: file.content_type(),
        bytes: file.content.bytes.clone(),
        name: Some(file.name.clone()),
    })
}

fn guest_content<'a>(state: &'a State, call: &Call<'_>) -> Result<(&'a Link, &'a File), ApiError> {
    let link = guest_link(state, call)?;
    let id = call.path.id.ok_or_else(ApiError::not_found)?;
    let file = shared_file(state, link.file, id).ok_or_else(ApiError::not_found)?;
    if file.kind == Kind::Folder {
        let message = "The ID does not belong to a file.";
        return Err(ApiError::about_file(400, "NotFile", message, file.id));
    }
    state.check_content(id)?;
    Ok((link, file))
}

fn guest_link<'a>(state: &'a State, call: &Call<'_>) -> Result<&'a Link, ApiError> {
    let Some(Session::Guest { link }) = call.session else {
        return Err(ApiError::unauthorized());
    };
    state
        .sharing
        .links
        .iter()
        .find(|found| found.id == link)
        .ok_or_else(ApiError::not_found)
}

fn shared_file(state: &State, root: u64, id: u64) -> Option<&File> {
    let file = state.files.get(id)?;
    let mut current = file;
    while current.id != root {
        current = state.files.get(current.parent?)?;
    }
    Some(file)
}

fn breadcrumbs(state: &State, root: u64, parent: &File) -> Vec<[Value; 2]> {
    state
        .files
        .ancestors(parent)
        .into_iter()
        .skip_while(|folder| folder.id != root)
        .map(|folder| [json!(folder.id), json!(folder.name)])
        .collect()
}

fn guest_parent_json(state: &State, call: &Call<'_>, link: &Link, parent: &File) -> Value {
    let mut json = detailed_json(state, call, parent, "_parent");
    if parent.id == link.file {
        json["parent_id"] = Value::Null;
    }
    for (field, path) in [("stream_url", "stream"), ("mp4_stream_url", "mp4/stream")] {
        if let Some(value) = json.get_mut(field) {
            *value = json!(guest_stream_url(call, link, parent.id, path));
        }
    }
    json
}

fn guest_stream_url(call: &Call<'_>, link: &Link, file: u64, path: &str) -> String {
    let token = link.token(call.setup);
    format!(
        "{}/v2/public_share/files/{file}/{path}?oauth_token={token}",
        call.base
    )
}
