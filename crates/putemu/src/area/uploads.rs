use std::collections::BTreeMap;

use serde_json::json;

use super::files::{MADE_UP_TEXT_LIMIT, ROOT, new_file_json};
use super::organize::{folder, number, post};
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Evidence, Operation, OptionKind};
use crate::world::State;

/// All uploaded bytes of one world. This keeps the memory small and is not a
/// limit of put.io.
const STORED_BYTES: usize = 64 * 1024 * 1024;

pub const OPERATIONS: &[Operation] = &[post(
    "files.upload",
    "/v2/files/upload",
    &[],
    &[
        ("file", OptionKind::File),
        ("filename", OptionKind::Text),
        ("parent_id", OptionKind::Number),
    ],
    Evidence::Live,
    upload,
)];

/// Uploads that did not reach their end.
#[derive(Debug, Default)]
pub struct Uploads {
    unfinished: BTreeMap<u64, Vec<u8>>,
    count: u64,
}

impl Uploads {
    pub fn begin(&mut self) -> u64 {
        self.count += 1;
        self.unfinished.insert(self.count, Vec::new());
        self.count
    }

    /// Takes an upload out, with the bytes that arrived.
    pub fn take(&mut self, id: u64) -> Option<Vec<u8>> {
        self.unfinished.remove(&id)
    }

    fn stored(&self) -> usize {
        self.unfinished.values().map(Vec::len).sum()
    }
}

impl State {
    /// Keeps the next bytes of an upload, if there is room for them.
    pub fn store(&mut self, id: u64, piece: &[u8]) -> Result<(), ApiError> {
        let stored = self.uploads.stored() + self.files.stored();
        if stored + piece.len() > STORED_BYTES {
            let limit = STORED_BYTES / 1024 / 1024;
            let message = format!("putemu keeps at most {limit} MB of uploads");
            return Err(ApiError::new(413, "PUTEMU_TOO_LARGE", message));
        }
        if let Some(bytes) = self.uploads.unfinished.get_mut(&id) {
            bytes.extend_from_slice(piece);
        }
        Ok(())
    }
}

fn upload(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let has_file = call.form.contains_key("file");
    let upload = call.upload.filter(|_| has_file);
    let bytes = upload.and_then(|id| state.uploads.take(id));
    let bytes = bytes.ok_or_else(|| ApiError::invalid_value("file"))?;
    let parent = match call.form.get("parent_id") {
        Some(_) => folder(state, number(call, "parent_id")?)?.id,
        None => ROOT,
    };
    let given = |field| call.form.get(field).filter(|name| !name.is_empty());
    let name = given("filename").or_else(|| given("file"));
    let name = name.ok_or_else(|| ApiError::invalid_value("filename"))?;
    if name.contains('/') || name.len() > MADE_UP_TEXT_LIMIT {
        return Err(ApiError::unknown(
            "putemu does not know what put.io does with this name".to_owned(),
        ));
    }
    if name.to_lowercase().ends_with(".torrent") {
        return Err(ApiError::unknown(
            "putemu does not start a transfer from a torrent file yet".to_owned(),
        ));
    }
    let id = state.files.create(parent, name, bytes, call.now);
    let file = state.files.get(id).ok_or_else(ApiError::not_found)?;
    ok(json!({ "file": new_file_json(state, call, file) }))
}
