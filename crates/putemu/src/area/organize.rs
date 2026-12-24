use std::collections::BTreeSet;

use serde_json::json;

use super::files::{File, Kind, Listing, ROOT, SORTS, account_sort, exact_time, file_json};
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Options};
use crate::world::State;

const MADE_UP_NAME_LIMIT: usize = 290;

pub const OPERATIONS: &[Operation] = &[
    post(
        "files.create-folder",
        "/v2/files/create-folder",
        &[],
        &[
            ("name", OptionKind::Text),
            ("parent_id", OptionKind::Number),
        ],
        Evidence::Live,
        create_folder,
    ),
    post(
        "files.rename",
        "/v2/files/rename",
        &[],
        &[("file_id", OptionKind::Number), ("name", OptionKind::Text)],
        Evidence::Live,
        rename,
    ),
    post(
        "files.move",
        "/v2/files/move",
        &[],
        &[
            ("file_ids", OptionKind::Text),
            ("cursor", OptionKind::Text),
            ("exclude_ids", OptionKind::Text),
            ("parent_id", OptionKind::Number),
        ],
        Evidence::Live,
        move_files,
    ),
    post(
        "files.delete",
        "/v2/files/delete",
        &[
            ("partial_delete", OptionKind::Flag),
            ("skip_nonexistents", OptionKind::Flag),
            ("skip_owner_check", OptionKind::Flag),
            ("skip_trash", OptionKind::Flag),
        ],
        SELECTION,
        Evidence::Live,
        delete,
    ),
    post(
        "files.set-sort-by",
        "/v2/files/set-sort-by",
        &[],
        &[
            ("file_id", OptionKind::Number),
            ("sort_by", OptionKind::OneOf(&SORTS)),
        ],
        Evidence::Live,
        set_sort_by,
    ),
    post(
        "files.remove-sort-by-settings",
        "/v2/files/remove-sort-by-settings",
        &[],
        &[],
        Evidence::Assumed,
        remove_sort_by_settings,
    ),
    post(
        "files.watch-status",
        "/v2/files/watch-status",
        &[],
        &[
            ("file_ids", OptionKind::Text),
            ("cursor", OptionKind::Text),
            ("exclude_ids", OptionKind::Text),
            ("watched", OptionKind::Text),
        ],
        Evidence::Live,
        set_watch_status,
    ),
];

/// Files by their ids, or everything that a cursor lists except some.
pub const SELECTION: Options = &[
    ("file_ids", OptionKind::Text),
    ("cursor", OptionKind::Text),
    ("exclude_ids", OptionKind::Text),
];

type Answer = fn(&mut State, &Call<'_>) -> Result<Reply, ApiError>;

pub const fn post(
    name: &'static str,
    path: &'static str,
    query: Options,
    form: Options,
    evidence: Evidence,
    answer: Answer,
) -> Operation {
    Operation {
        name,
        method: Method::Post,
        path,
        access: Access::Account,
        query,
        form,
        evidence,
        answer,
    }
}

fn number(call: &Call<'_>, field: &str) -> Result<u64, ApiError> {
    call.form
        .get(field)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| ApiError::invalid_value(field))
}

pub fn ids(call: &Call<'_>, field: &str) -> Result<Vec<u64>, ApiError> {
    let text = call.form.get(field).map_or("", String::as_str);
    text.split(',')
        .filter(|id| !id.is_empty())
        .map(|id| id.trim().parse())
        .collect::<Result<_, _>>()
        .map_err(|_| ApiError::invalid_value(field))
}

fn selected(state: &State, call: &Call<'_>) -> Result<Vec<u64>, ApiError> {
    let Some(cursor) = call.form.get("cursor").filter(|text| !text.is_empty()) else {
        return ids(call, "file_ids");
    };
    let listing =
        Listing::of_cursor(cursor).ok_or_else(|| ApiError::not_understood(400, "BadRequest"))?;
    let excluded = ids(call, "exclude_ids")?;
    let files = listing.files(state).into_iter().map(|file| file.id);
    Ok(files.filter(|id| !excluded.contains(id)).collect())
}

fn missing(id: u64) -> ApiError {
    ApiError::about_file(404, "FileNotFound", "File not found.", id)
}

/// Any file that a client may change, which the root folder is not.
fn own_file(state: &State, id: u64) -> Result<&File, ApiError> {
    state
        .files
        .get(id)
        .filter(|file| file.id != ROOT)
        .ok_or_else(|| missing(id))
}

fn checked_name(call: &Call<'_>) -> Result<String, ApiError> {
    let name = call
        .form
        .get("name")
        .ok_or_else(|| ApiError::invalid_value("name"))?;
    let refuse = |error_type, message: &str| Err(ApiError::new(400, error_type, message));
    if name.trim().is_empty() {
        return refuse("EMPTY_NAME", "Name cannot be empty");
    }
    if name.contains('/') {
        return refuse("SLASH_IN_NAME", "Name cannot contain a slash");
    }
    if name.len() > MADE_UP_NAME_LIMIT {
        return refuse("NAME_TOO_LONG", "Name is too long");
    }
    Ok(name.clone())
}

fn is_taken(state: &State, folder: u64, name: &str, file: Option<u64>) -> bool {
    let name = name.to_lowercase();
    let files = state.files.children(folder);
    files
        .into_iter()
        .any(|other| other.name.to_lowercase() == name && Some(other.id) != file)
}

fn taken() -> ApiError {
    ApiError::new(400, "NAME_ALREADY_EXIST", "Name already exist")
}

fn folder(state: &State, id: u64) -> Result<&File, ApiError> {
    let folder = state.files.get(id).ok_or_else(|| missing(id))?;
    if folder.kind != Kind::Folder {
        let message = "The ID does not belong to a folder.";
        return Err(ApiError::about_file(400, "NotFolder", message, id));
    }
    Ok(folder)
}

fn create_folder(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let name = checked_name(call)?;
    let parent = match call.form.get("parent_id") {
        Some(_) => folder(state, number(call, "parent_id")?)?.id,
        None => ROOT,
    };
    if is_taken(state, parent, &name, None) {
        return Err(taken());
    }
    let id = state
        .files
        .create_folder(parent, &name, Some(account_sort(state)), call.now);
    let file = state.files.get(id).ok_or_else(|| missing(id))?;
    let mut json = file_json(state, call, file);
    for (field, time) in [
        ("created_at", &file.created_at),
        ("updated_at", &file.updated_at),
    ] {
        json.insert(field.to_owned(), json!(time));
    }
    ok(json!({ "file": json }))
}

fn rename(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = number(call, "file_id")?;
    let parent = own_file(state, id)
        .map_err(|error| ApiError {
            extra: json!({}),
            ..error
        })?
        .parent
        .unwrap_or(ROOT);
    let name = checked_name(call)?;
    if is_taken(state, parent, &name, Some(id)) {
        return Err(taken());
    }
    if let Some(file) = state.files.get_mut(id) {
        file.name = name;
        file.updated_at = exact_time(call.now);
    }
    ok(json!({}))
}

fn move_files(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let target = folder(state, number(call, "parent_id")?)?.id;
    let mut errors = Vec::new();
    for id in selected(state, call)? {
        if let Err(error) = move_file(state, id, target) {
            errors.push(json!({
                "error_type": error.error_type,
                "id": id,
                "name": state.files.get(id).map(|file| &file.name),
                "status_code": error.status,
            }));
        }
    }
    ok(json!({ "errors": errors }))
}

fn move_file(state: &mut State, id: u64, target: u64) -> Result<(), ApiError> {
    let file = own_file(state, id)?;
    let folder = folder(state, target)?;
    let above = state.files.ancestors(folder);
    if target == id || above.iter().any(|folder| folder.id == id) {
        let message = "A folder cannot move into itself";
        return Err(ApiError::new(400, "BadRequest", message));
    }
    if is_taken(state, target, &file.name, None) {
        return Err(taken());
    }
    if let Some(file) = state.files.get_mut(id) {
        file.parent = Some(target);
    }
    Ok(())
}

fn delete(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let selected: BTreeSet<_> = selected(state, call)?.into_iter().collect();
    let use_trash = state.account.is_on("trash_enabled") && !call.flag("skip_trash");
    for id in selected {
        // Missing files are no error, and a folder can take a later one with it.
        if own_file(state, id).is_err() {
            continue;
        }
        if use_trash {
            state.files.move_to_trash(id, call.now);
        } else {
            state.files.remove(id);
        }
    }
    ok(json!({ "cursor": null, "skipped": 0 }))
}

fn set_sort_by(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = folder(state, number(call, "file_id")?)?.id;
    let wanted = call.form.get("sort_by");
    let sort_by = SORTS
        .into_iter()
        .find(|known| Some(*known) == wanted.map(String::as_str))
        .ok_or_else(|| ApiError::new(400, "BadRequest", "invalid sort_by param"))?;
    if let Some(folder) = state.files.get_mut(id) {
        folder.sort_by = Some(sort_by);
    }
    ok(json!({}))
}

fn remove_sort_by_settings(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    let ids: Vec<_> = state.files.all().map(|file| file.id).collect();
    for id in ids {
        if let Some(file) = state.files.get_mut(id) {
            file.sort_by = None;
        }
    }
    ok(json!({}))
}

/// A watched file keeps its saved position. One second stands for "watched".
fn set_watch_status(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state.account.saves_positions()?;
    let watched = call
        .form
        .get("watched")
        .ok_or_else(|| ApiError::invalid_value("watched"))?;
    // In a form every text turns it on, also `0` and `false`.
    let watched = match call.json.get("watched") {
        Some(value) => *value == json!(true),
        None => !watched.is_empty(),
    };
    for id in selected(state, call)? {
        let saved = state.files.get(id).map_or(0, File::start_from);
        let seconds = if watched { saved.max(1) } else { 0 };
        state.files.set_start_from(id, seconds);
    }
    ok(json!({}))
}
