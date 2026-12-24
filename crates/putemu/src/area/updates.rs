use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde_json::{Value, json};

use super::account::PUSH_TOKEN;
use super::files::{ROOT, file_json};
use crate::api::{ApiError, Call, Reply};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Options};
use crate::world::State;

/// A client that lost its connection comes back much sooner.
const FORGET_AFTER: Duration = Duration::from_secs(30);
/// SockJS adds the time to each address, so no cache answers.
const TIME: Options = &[("t", OptionKind::Text)];

pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "updates.info",
        method: Method::Get,
        path: "/socket/sockjs/info",
        access: Access::Public,
        query: TIME,
        form: &[],
        evidence: Evidence::Documented,
        answer: info,
    },
    Operation {
        name: "updates.open",
        method: Method::Post,
        path: "/socket/sockjs/{server}/{session}/xhr_streaming",
        access: Access::Public,
        query: TIME,
        form: &[],
        evidence: Evidence::Documented,
        answer: open,
    },
    Operation {
        name: "updates.send",
        method: Method::Post,
        path: "/socket/sockjs/{server}/{session}/xhr_send",
        access: Access::Public,
        query: TIME,
        form: &[("text", OptionKind::Text)],
        evidence: Evidence::Documented,
        answer: send,
    },
];

/// The clients that hear what changes.
#[derive(Debug, Default)]
pub struct Updates {
    sessions: BTreeMap<String, Session>,
    connections: u64,
}

#[derive(Debug)]
struct Session {
    /// Links in an update start with the address that the client used.
    base: String,
    /// Only the last connection hears updates.
    connection: u64,
    is_new: bool,
    is_refused: bool,
    /// What the client knows, after it signed in.
    seen: Option<Seen>,
    asked_at: Instant,
}

/// One open reply.
#[derive(Clone, Debug)]
pub struct Connection {
    session: String,
    number: u64,
}

/// What an open reply says next.
#[derive(Debug, Default)]
pub struct Frames {
    pub text: String,
    pub is_last: bool,
}

#[derive(Debug)]
struct Seen {
    files: BTreeMap<u64, Value>,
    transfers: BTreeMap<u64, Value>,
    conversions: BTreeMap<u64, Value>,
}

impl Seen {
    fn new(state: &State, base: &str, now: Timestamp) -> Self {
        let files = state.files.all().filter(|file| file.id != ROOT);
        Self {
            files: files
                .map(|file| (file.id, file_json(state, base, file).into()))
                .collect(),
            transfers: state.transfers_json(now).collect(),
            conversions: state.conversions.all_json(now).collect(),
        }
    }

    /// Every difference to `new`, as an update of put.io.
    fn updates(&self, new: &Self) -> Vec<Value> {
        let mut updates = Vec::new();
        let mut add = |name: &str, value: &Value| {
            updates.push(json!({ "type": name, "value": value }));
        };
        for (id, file) in &new.files {
            match self.files.get(id) {
                None => add("file_create", file),
                Some(old) if old["parent_id"] != file["parent_id"] => {
                    let mut file = file.clone();
                    file["old_parent_id"] = old["parent_id"].clone();
                    add("file_move", &file);
                }
                Some(old) if old != file => add("file_update", file),
                Some(_) => {}
            }
        }
        for (_, file) in gone(&self.files, &new.files) {
            add("file_delete", file);
        }
        for (id, transfer) in &new.transfers {
            match self.transfers.get(id) {
                None => add("transfer_create", transfer),
                Some(old) if old != transfer => add("transfer_update", transfer),
                Some(_) => {}
            }
        }
        for (_, transfer) in gone(&self.transfers, &new.transfers) {
            add("transfer_delete", transfer);
        }
        if self.transfers.len() != new.transfers.len() {
            add("transfers_count", &json!(new.transfers.len()));
        }
        for (id, conversion) in &new.conversions {
            if self.conversions.get(id) != Some(conversion) {
                add("mp4_update", conversion);
            }
        }
        updates
    }
}

fn gone<'a>(
    old: &'a BTreeMap<u64, Value>,
    new: &'a BTreeMap<u64, Value>,
) -> impl Iterator<Item = (&'a u64, &'a Value)> {
    old.iter().filter(|(id, _)| !new.contains_key(id))
}

impl State {
    /// Compares what the client knows with what is true now.
    pub fn next_frames(&mut self, connection: &Connection, now: Timestamp) -> Frames {
        let last = |text: &str| Frames {
            text: text.to_owned(),
            is_last: true,
        };
        let Some(mut session) = self.updates.sessions.remove(&connection.session) else {
            return last("");
        };
        let mut frames = Frames::default();
        if session.connection != connection.number {
            frames = last("c[2010,\"Another connection still open\"]\n");
        } else {
            session.asked_at = Instant::now();
            if std::mem::take(&mut session.is_new) {
                frames.text.push_str("o\n");
            }
            if session.is_refused {
                return last("c[4001,\"Unauthorized\"]\n");
            }
            if let Some(seen) = &mut session.seen {
                let new = Seen::new(self, &session.base, now);
                let updates = seen.updates(&new);
                if !updates.is_empty() {
                    let texts: Vec<_> = updates.iter().map(Value::to_string).collect();
                    frames.text.push_str(&format!("a{}\n", json!(texts)));
                }
                *seen = new;
            }
        }
        self.updates
            .sessions
            .insert(connection.session.clone(), session);
        frames
    }
}

fn info(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Json(json!({
        "cookie_needed": false, "entropy": 1, "origins": ["*:*"], "websocket": false,
    })))
}

fn session_name(call: &Call<'_>) -> String {
    call.path.text.join("/")
}

fn open(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let updates = &mut state.updates;
    updates
        .sessions
        .retain(|_, session| session.asked_at.elapsed() < FORGET_AFTER);
    updates.connections += 1;
    let number = updates.connections;
    let session = session_name(call);
    updates
        .sessions
        .entry(session.clone())
        .and_modify(|session| session.connection = number)
        .or_insert_with(|| Session {
            base: call.base.to_owned(),
            connection: number,
            is_new: true,
            is_refused: false,
            seen: None,
            asked_at: Instant::now(),
        });
    Ok(Reply::Updates(Connection { session, number }))
}

/// The first message of a client is its token.
fn send(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let name = session_name(call);
    let session = state.updates.sessions.get(&name);
    let session = session.filter(|session| !session.is_refused);
    let session = session.ok_or_else(ApiError::not_found)?;
    let text = call.form.get("text").map_or("", String::as_str);
    let messages: Vec<String> = serde_json::from_str(text)
        .map_err(|_| ApiError::new(400, "BadRequest", "The body is not a list of messages"))?;
    let [token] = messages.as_slice() else {
        return Err(not_passed_on());
    };
    if session.seen.is_some() {
        return Err(not_passed_on());
    }
    let is_valid = token == PUSH_TOKEN;
    let seen = is_valid.then(|| Seen::new(state, &session.base, call.now));
    if let Some(session) = state.updates.sessions.get_mut(&name) {
        session.seen = seen;
        session.is_refused = !is_valid;
    }
    Ok(Reply::Empty {
        status: 204,
        headers: Vec::new(),
    })
}

fn not_passed_on() -> ApiError {
    let message = "putemu does not pass messages from one client to another yet";
    ApiError::unknown(message.to_owned())
}
