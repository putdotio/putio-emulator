use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::files::{Kind, Trashed, file_json, page_size, time_text};
use super::organize::{SELECTION, ids, post};
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Operation, OptionKind, get};
use crate::world::State;

const DEFAULT_PAGE: usize = 50;
const MADE_UP_DAYS: i64 = 11;

pub const OPERATIONS: &[Operation] = &[
    get(
        "trash.list",
        "/v2/trash/list",
        Access::Account,
        &[("per_page", OptionKind::Number)],
        Evidence::Live,
        list,
    ),
    post(
        "trash.list.continue",
        "/v2/trash/list/continue",
        &[("per_page", OptionKind::Number)],
        &[
            ("cursor", OptionKind::Text),
            ("per_page", OptionKind::Number),
        ],
        Evidence::Assumed,
        list_continue,
    ),
    post(
        "trash.restore",
        "/v2/trash/restore",
        &[],
        SELECTION,
        Evidence::Live,
        restore,
    ),
    post(
        "trash.delete",
        "/v2/trash/delete",
        &[],
        SELECTION,
        Evidence::Live,
        delete,
    ),
    post(
        "trash.empty",
        "/v2/trash/empty",
        &[],
        &[],
        Evidence::Assumed,
        empty,
    ),
];

fn list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let mut body = page(state, call, 0, page_size(call).unwrap_or(DEFAULT_PAGE));
    let trash = state.files.trash();
    body["total"] = json!(trash.len());
    body["trash_size"] = json!(trash.iter().map(Trashed::size).sum::<u64>());
    ok(body)
}

fn list_continue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let (start, size) = cursor(call)?;
    ok(page(state, call, start, page_size(call).unwrap_or(size)))
}

fn cursor(call: &Call<'_>) -> Result<(usize, usize), ApiError> {
    call.form
        .get("cursor")
        .and_then(|cursor| cursor.strip_prefix("putemu-trash:"))
        .and_then(|cursor| cursor.split_once(':'))
        .and_then(|(start, size)| Some((start.parse().ok()?, size.parse().ok()?)))
        .ok_or_else(|| ApiError::not_understood(400, "BadRequest"))
}

fn page(state: &State, call: &Call<'_>, start: usize, size: usize) -> Value {
    let trash = state.files.trash();
    let end = start.saturating_add(size);
    let cursor = (end < trash.len()).then(|| format!("putemu-trash:{end}:{size}"));
    let newest_first = trash.iter().rev().skip(start).take(size);
    let files: Vec<_> = newest_first
        .filter_map(|entry| trashed_json(state, call, entry))
        .collect();
    json!({ "cursor": cursor, "files": files })
}

fn trashed_json(state: &State, call: &Call<'_>, entry: &Trashed) -> Option<Value> {
    const FIELDS: [&str; 11] = [
        "content_type",
        "created_at",
        "extension",
        "file_type",
        "first_accessed_at",
        "folder_type",
        "icon",
        "id",
        "name",
        "parent_id",
        "screenshot",
    ];
    let mut json = file_json(state, call, entry.files.first()?);
    json.retain(|name, _| FIELDS.contains(&name.as_str()));
    let kept = SignedDuration::from_hours(24 * MADE_UP_DAYS);
    let expires = entry.deleted_at.checked_add(kept);
    let expires = expires.unwrap_or(Timestamp::MAX);
    if entry.files.first()?.kind == Kind::Folder {
        json.insert("screenshot".to_owned(), json!([null]));
    }
    json.insert("size".to_owned(), json!(entry.size()));
    json.insert("deleted_at".to_owned(), json!(time_text(entry.deleted_at)));
    json.insert("expiration_date".to_owned(), json!(time_text(expires)));
    Some(Value::Object(json))
}

/// The chosen entries, or an error when one of them is not in the trash.
fn selected(state: &State, call: &Call<'_>) -> Result<Vec<u64>, ApiError> {
    let trash: Vec<_> = state.files.trash().iter().filter_map(Trashed::id).collect();
    if call.form.get("cursor").is_some_and(|text| !text.is_empty()) {
        cursor(call)?;
        let excluded = ids(call, "exclude_ids")?;
        return Ok(trash
            .into_iter()
            .filter(|id| !excluded.contains(id))
            .collect());
    }
    let ids = ids(call, "file_ids")?;
    if ids.iter().any(|id| !trash.contains(id)) {
        let message = "File not found in trash";
        return Err(ApiError::new(404, "TRASH_FILE_NOT_FOUND", message));
    }
    Ok(ids)
}

fn restore(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let ids = selected(state, call)?;
    let entries = ids
        .into_iter()
        .filter_map(|id| state.files.take_trashed(id))
        .collect();
    state.files.restore(entries, call.now);
    ok(json!({}))
}

fn delete(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    for id in selected(state, call)? {
        state.files.take_trashed(id);
    }
    ok(json!({}))
}

fn empty(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    let ids: Vec<_> = state.files.trash().iter().filter_map(Trashed::id).collect();
    for id in ids {
        state.files.take_trashed(id);
    }
    ok(json!({}))
}
