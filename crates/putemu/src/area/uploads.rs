use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};

use jiff::Timestamp;
use serde_json::json;

use super::auth::base64;
use super::files::{MADE_UP_TEXT_LIMIT, ROOT, new_file_json};
use super::organize::{folder, number, post};
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Values};
use crate::world::State;

/// All uploaded bytes of one world. This keeps the memory small and is not a
/// limit of put.io.
pub const STORED_BYTES: usize = 64 * 1024 * 1024;

/// The protocol of these requests. Each reply names its version.
pub const TUS: (&str, &str) = ("/files/", "tus-resumable");
pub const TUS_VERSION: &str = "1.0.0";
/// What a web page may read of a `tus` reply.
pub const EXPOSED: &str = "Location, Putio-File-Id, Putio-Transfer-Id, Tus-Resumable, \
                           Upload-Length, Upload-Offset";

pub const OPERATIONS: &[Operation] = &[
    post(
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
    ),
    post("uploads.create", TUS.0, &[], &[], Evidence::Live, create),
    Operation {
        name: "uploads.offset",
        method: Method::Head,
        path: "/files/{upload}",
        access: Access::Account,
        query: &[],
        form: &[],
        evidence: Evidence::Live,
        answer: offset,
    },
    Operation {
        name: "uploads.append",
        method: Method::Patch,
        path: "/files/{upload}",
        access: Access::Account,
        query: &[],
        form: &[("body", OptionKind::File)],
        evidence: Evidence::Live,
        answer: append,
    },
];

/// The bytes that no file has so far.
#[derive(Debug)]
pub struct Uploads {
    /// A part of each address, new after a reset and a restart. The web app remembers
    /// addresses, and an old one must never lead to another upload.
    life: u64,
    forms: BTreeMap<u64, Vec<u8>>,
    resumable: BTreeMap<u64, Resumable>,
    count: u64,
}

/// A `tus` upload.
#[derive(Debug)]
struct Resumable {
    name: String,
    parent: u64,
    length: usize,
    bytes: Vec<u8>,
    turn: u64,
    made: Option<Made>,
}

/// What an upload became.
#[derive(Clone, Copy, Debug)]
enum Made {
    File(u64),
    Transfer(u64),
}

/// The right to add bytes to an upload. Only the last one counts, because a client can come
/// back before `putemu` hears that its old connection is gone.
#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub id: u64,
    number: u64,
}

impl Default for Uploads {
    fn default() -> Self {
        Self {
            life: RandomState::new().hash_one(()),
            forms: BTreeMap::new(),
            resumable: BTreeMap::new(),
            count: 0,
        }
    }
}

impl Uploads {
    /// The name in the address of an upload.
    fn name(&self, id: u64) -> String {
        format!("{:016x}-{id}", self.life)
    }

    fn id(&self, name: &str) -> Result<u64, ApiError> {
        let id = name.rsplit('-').next().and_then(|id| id.parse().ok());
        id.filter(|id| self.name(*id) == name)
            .ok_or_else(ApiError::not_found)
    }

    pub fn begin(&mut self) -> Turn {
        self.count += 1;
        self.forms.insert(self.count, Vec::new());
        Turn {
            id: self.count,
            number: 0,
        }
    }

    /// Forgets the bytes of a form.
    pub fn leave(&mut self, id: u64) {
        self.forms.remove(&id);
    }

    /// A request with a wrong offset takes no turn from the one that is on its way.
    pub fn resume(&mut self, name: &str, offset: Option<usize>) -> Result<Turn, ApiError> {
        let id = self.id(name)?;
        let upload = self.resumable.get_mut(&id);
        let upload = upload.ok_or_else(ApiError::not_found)?;
        if offset != Some(upload.offset()) {
            let message = "The upload does not go on at this offset";
            return Err(ApiError::new(409, "Conflict", message));
        }
        upload.turn += 1;
        let number = upload.turn;
        Ok(Turn { id, number })
    }

    /// The upload, but only for the request that has the last turn.
    fn current(&mut self, turn: Turn) -> Result<&mut Resumable, ApiError> {
        let upload = self.resumable.get_mut(&turn.id);
        let upload = upload.ok_or_else(ApiError::not_found)?;
        if upload.turn != turn.number {
            let message = "The client goes on with this upload in another request";
            return Err(ApiError::new(409, "Conflict", message));
        }
        Ok(upload)
    }

    fn stored(&self) -> usize {
        let resumable = self.resumable.values().map(|upload| &upload.bytes);
        self.forms.values().chain(resumable).map(Vec::len).sum()
    }
}

impl Resumable {
    fn offset(&self) -> usize {
        match self.made {
            Some(_) => self.length,
            None => self.bytes.len(),
        }
    }

    fn reply(&self, status: u16, mut headers: Vec<(&'static str, String)>) -> Reply {
        match self.made {
            Some(Made::File(id)) => headers.push(("putio-file-id", id.to_string())),
            Some(Made::Transfer(id)) => headers.push(("putio-transfer-id", id.to_string())),
            None => {}
        }
        Reply::Empty { status, headers }
    }
}

impl State {
    /// Whether the memory has room for more bytes.
    fn has_room(&self, length: usize) -> Result<(), ApiError> {
        let stored = self.uploads.stored()
            + self.files.stored()
            + self.transfers.stored()
            + self.history.stored();
        if length <= STORED_BYTES.saturating_sub(stored) {
            return Ok(());
        }
        let limit = STORED_BYTES / 1024 / 1024;
        let message = format!("putemu keeps at most {limit} MB of uploads until a reset");
        Err(ApiError::new(413, "PUTEMU_TOO_LARGE", message))
    }

    /// Keeps the next bytes of an upload. A `tus` upload that finds no room goes away, because
    /// it can never end.
    pub fn store(&mut self, turn: Turn, piece: &[u8]) -> Result<(), ApiError> {
        let has_room = self.has_room(piece.len());
        if let Some(bytes) = self.uploads.forms.get_mut(&turn.id) {
            has_room?;
            bytes.extend_from_slice(piece);
            return Ok(());
        }
        let upload = self.uploads.current(turn)?;
        if upload.offset() + piece.len() > upload.length {
            let message = "The upload is longer than its client said";
            return Err(ApiError::new(413, "PUTEMU_TOO_LARGE", message));
        }
        if let Err(error) = has_room {
            self.uploads.resumable.remove(&turn.id);
            return Err(error);
        }
        upload.bytes.extend_from_slice(piece);
        Ok(())
    }

    /// Makes the file or the transfer of an upload that has all its bytes.
    fn keep(&mut self, name: &str, parent: u64, mut bytes: Vec<u8>, now: Timestamp) -> Made {
        if name.to_lowercase().ends_with(".torrent") {
            bytes.shrink_to_fit();
            Made::Transfer(self.add_torrent(name, parent, bytes.into(), now))
        } else {
            Made::File(self.files.create(parent, name, bytes, now))
        }
    }

    fn finish(&mut self, id: u64, now: Timestamp) -> Result<&Resumable, ApiError> {
        let upload = self.uploads.resumable.get_mut(&id);
        let upload = upload.ok_or_else(ApiError::not_found)?;
        if upload.made.is_none() && upload.bytes.len() == upload.length {
            let (name, parent) = (upload.name.clone(), upload.parent);
            let bytes = std::mem::take(&mut upload.bytes);
            let parent = self.files.get(parent).map_or(ROOT, |folder| folder.id);
            let made = self.keep(&name, parent, bytes, now);
            if let Some(upload) = self.uploads.resumable.get_mut(&id) {
                upload.made = Some(made);
            }
        }
        self.uploads
            .resumable
            .get(&id)
            .ok_or_else(ApiError::not_found)
    }
}

fn checked_name(name: Option<&String>) -> Result<&str, ApiError> {
    let name = name.ok_or_else(|| ApiError::invalid_value("filename"))?;
    if name.contains('/') || name.len() > MADE_UP_TEXT_LIMIT {
        return Err(ApiError::unknown(
            "putemu does not know what put.io does with this name".to_owned(),
        ));
    }
    Ok(name)
}

fn upload(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let has_file = call.form.contains_key("file");
    let upload = call.upload.filter(|_| has_file);
    let bytes = upload.and_then(|turn| state.uploads.forms.remove(&turn.id));
    let bytes = bytes.ok_or_else(|| ApiError::invalid_value("file"))?;
    let parent = match call.form.get("parent_id") {
        Some(_) => folder(state, number(call, "parent_id")?)?.id,
        None => ROOT,
    };
    let given = |field| call.form.get(field).filter(|name| !name.is_empty());
    let name = checked_name(given("filename").or_else(|| given("file")))?;
    match state.keep(name, parent, bytes, call.now) {
        Made::File(id) => {
            let file = state.files.get(id).ok_or_else(ApiError::not_found)?;
            ok(json!({ "file": new_file_json(state, call, file) }))
        }
        Made::Transfer(id) => ok(json!({ "transfer": state.transfer_json(id, call.now) })),
    }
}

/// Reads `name dGV4dA==,other dGV4dA==`.
fn metadata(text: &str) -> Option<Values> {
    let fields = text.split(',').map(str::trim);
    let fields = fields.filter(|field| !field.is_empty()).map(|field| {
        let (name, value) = field.split_once(' ').unwrap_or((field, ""));
        Some((name.to_owned(), String::from_utf8(base64(value)?).ok()?))
    });
    fields.collect()
}

fn create(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let length = call
        .header("upload-length")
        .and_then(|text| text.parse().ok());
    let length = length.ok_or_else(|| ApiError::invalid_value("Upload-Length"))?;
    let mut fields = metadata(call.header("upload-metadata").unwrap_or_default())
        .ok_or_else(|| ApiError::invalid_value("Upload-Metadata"))?;
    fields.retain(|_, value| !value.is_empty());
    // The web app sends a type too. The file gets its type from its name.
    let known = ["name", "parent_id", "type"];
    if let Some(name) = fields.keys().find(|name| !known.contains(&name.as_str())) {
        let message = format!("putemu does not know {name} of an upload yet");
        return Err(ApiError::unknown(message));
    }
    let parent = match fields.get("parent_id") {
        Some(id) => {
            let id = id
                .parse()
                .map_err(|_| ApiError::invalid_value("parent_id"))?;
            folder(state, id)?.id
        }
        None => ROOT,
    };
    state.has_room(length)?;
    let upload = Resumable {
        name: checked_name(fields.get("name"))?.to_owned(),
        parent,
        length,
        bytes: Vec::new(),
        turn: 0,
        made: None,
    };
    state.uploads.count += 1;
    let id = state.uploads.count;
    state.uploads.resumable.insert(id, upload);
    let location = vec![(
        "location",
        format!("{}{}{}", call.base, TUS.0, state.uploads.name(id)),
    )];
    Ok(state.finish(id, call.now)?.reply(201, location))
}

/// The client goes on from here, so its old connection adds nothing more. All bytes can be
/// there without a file, when that connection broke before its end.
fn offset(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = state.uploads.id(call.key())?;
    if let Some(upload) = state.uploads.resumable.get_mut(&id) {
        upload.turn += 1;
    }
    let upload = state.finish(id, call.now)?;
    let headers = vec![
        ("upload-offset", upload.offset().to_string()),
        ("upload-length", upload.length.to_string()),
        ("cache-control", "no-store".to_owned()),
    ];
    Ok(upload.reply(200, headers))
}

fn append(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let turn = call.upload.ok_or_else(ApiError::not_found)?;
    state.uploads.current(turn)?;
    let upload = state.finish(turn.id, call.now)?;
    let offset = vec![("upload-offset", upload.offset().to_string())];
    Ok(upload.reply(204, offset))
}
