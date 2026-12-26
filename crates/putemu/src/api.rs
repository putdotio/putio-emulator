use axum::body::Bytes;
use axum::http::HeaderMap;
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::area::auth::Session;
use crate::area::updates::Connection;
use crate::area::uploads::Turn;
use crate::operation::{Access, Operation, Options, PathValues, Values};
use crate::world::{Setup, State};

#[derive(Debug)]
pub struct Call<'a> {
    pub operation: &'static Operation,
    pub path: PathValues,
    pub query: Values,
    pub form: Values,
    /// The body when it is JSON, with the types that `form` does not keep.
    pub json: Value,
    /// The unfinished upload that has the bytes of the request.
    pub upload: Option<Turn>,
    pub session: Option<Session>,
    pub headers: &'a HeaderMap,
    pub setup: &'a Setup,
    /// The address that the client used, so links in the reply work for it.
    pub base: &'a str,
    pub now: Timestamp,
}

#[derive(Debug)]
pub enum Reply {
    Json(Value),
    Redirect(String),
    /// Everything that it says is in its headers.
    Empty {
        status: u16,
        headers: Vec<(&'static str, String)>,
    },
    /// Stays open and says what changes.
    Updates(Connection),
    Text {
        content_type: &'static str,
        text: String,
        download_name: Option<String>,
        cache_control: Option<&'static str>,
    },
    Content {
        content_type: &'static str,
        bytes: Bytes,
        name: Option<String>,
    },
}

const UNKNOWN_REQUEST: &str = "PUTEMU_UNKNOWN_REQUEST";

#[derive(Debug, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub error_type: &'static str,
    pub message: String,
    pub extra: Value,
}

impl ApiError {
    pub fn new(status: u16, error_type: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            error_type,
            message: message.into(),
            extra: json!({}),
        }
    }

    /// For everything that `putemu` cannot answer yet. The log counts it.
    pub fn unknown(message: String) -> Self {
        Self::new(501, UNKNOWN_REQUEST, message)
    }

    pub fn foreign() -> Self {
        let message = "putemu answers only programs and web pages of this machine";
        Self::new(403, "PUTEMU_FOREIGN_REQUEST", message)
    }

    /// For a request that began before a reset.
    pub fn reset() -> Self {
        let message = "putemu started this world again before it could answer";
        Self::new(503, "PUTEMU_RESET", message)
    }

    pub fn is_unknown(&self) -> bool {
        self.error_type == UNKNOWN_REQUEST
    }

    pub fn body(&self) -> Value {
        json!({
            "error_id": null,
            "error_message": self.message,
            "error_type": self.error_type,
            "error_uri": "http://api.put.io/v2/docs",
            "extra": self.extra,
            "status": "ERROR",
            "status_code": self.status,
        })
    }

    pub fn not_found() -> Self {
        Self::new(
            404,
            "NotFound",
            "The requested URL was not found on the server. If you entered the URL manually \
             please check your spelling and try again.",
        )
    }

    pub fn unauthorized() -> Self {
        Self::new(
            401,
            "Unauthorized",
            "The server could not verify that you are authorized to access the URL requested. \
             You either supplied the wrong credentials (e.g. a bad password), or your browser \
             doesn't understand how to supply the credentials required.",
        )
    }

    pub fn not_understood(status: u16, error_type: &'static str) -> Self {
        let message =
            "The browser (or proxy) sent a request that this server could not understand.";
        Self::new(status, error_type, message)
    }

    pub fn invalid_value(key: &str) -> Self {
        Self::new(400, "BadRequest", format!("Invalid value for key: '{key}'"))
    }

    pub fn about_file(status: u16, error_type: &'static str, message: &str, id: u64) -> Self {
        Self {
            extra: json!({ "file_id": id }),
            ..Self::new(status, error_type, message)
        }
    }
}

/// Whether this session may use the operation.
pub fn check_access(operation: &Operation, session: Option<&Session>) -> Result<(), ApiError> {
    match (operation.access, session) {
        (Access::Public, _)
        | (Access::Account, Some(Session::Account { .. }))
        | (Access::Media | Access::Subtitle, Some(Session::Account { .. } | Session::Download))
        | (Access::Guest, Some(Session::Guest { .. })) => Ok(()),
        (_, Some(_)) => Err(ApiError::not_understood(401, "invalid_scope")),
        (Access::Media, None) => {
            let message = "You have to login with proper credentials";
            Err(ApiError::new(401, "Unauthorized", message))
        }
        (Access::Account | Access::Subtitle | Access::Guest, None) => Err(ApiError::unauthorized()),
    }
}

pub fn answer(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    check_access(call.operation, call.session.as_ref())?;
    if let Some(session) = &call.session {
        state.auth.mark_used(session, call.now);
    }
    if let (Access::Media, Some(id)) = (call.operation.access, call.file()) {
        state.check_content(id)?;
    }
    (call.operation.answer)(state, call)
}

impl State {
    pub fn check_content(&self, id: u64) -> Result<(), ApiError> {
        if self.lost_files.contains(&id) {
            let message = "The content of this file is lost";
            return Err(ApiError::about_file(410, "FILE_LOST", message, id));
        }
        Ok(())
    }
}

impl Call<'_> {
    /// The file in the path. Links of a stream have it at the end of their key.
    fn file(&self) -> Option<u64> {
        let of_key = || self.key().rsplit_once('-')?.1.parse().ok();
        self.path.id.or_else(of_key)
    }

    pub fn key(&self) -> &str {
        self.path.text.first().map_or("", String::as_str)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn flag(&self, name: &str) -> bool {
        let is_on = |options: Options, values: &Values| {
            let known = options.iter().find(|(known, _)| *known == name);
            known.is_some_and(|(_, kind)| values.get(name).is_some_and(|value| kind.is_on(value)))
        };
        is_on(self.operation.query, &self.query) || is_on(self.operation.form, &self.form)
    }
}

pub fn ok(mut body: Value) -> Result<Reply, ApiError> {
    body["status"] = json!("OK");
    Ok(Reply::Json(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::{Evidence, Method, OptionKind};
    use crate::world::Options;

    #[test]
    fn reads_a_flag_from_the_place_that_declares_it() {
        static OPERATION: Operation = Operation {
            name: "test",
            method: Method::Post,
            path: "/test",
            access: Access::Public,
            query: &[("in_query", OptionKind::Flag)],
            form: &[("in_form", OptionKind::Flag)],
            evidence: Evidence::Assumed,
            answer: |_, _| ok(json!({})),
        };
        let setup = Setup::new(1, ([127, 0, 0, 1], 1).into(), Options::default());
        let flags = |query: &[&str], form: &[&str], value: &str| {
            let values = |names: &[&str]| -> Values {
                names
                    .iter()
                    .map(|name| ((*name).to_owned(), value.to_owned()))
                    .collect()
            };
            let call = Call {
                operation: &OPERATION,
                path: PathValues::default(),
                query: values(query),
                form: values(form),
                json: Value::Null,
                upload: None,
                session: None,
                headers: &HeaderMap::new(),
                setup: &setup,
                base: "",
                now: Timestamp::UNIX_EPOCH,
            };
            (call.flag("in_query"), call.flag("in_form"))
        };
        assert_eq!(flags(&["in_query"], &["in_form"], "1"), (true, true));
        assert_eq!(flags(&["in_query"], &["in_form"], "0"), (false, false));
        assert_eq!(flags(&["in_form"], &["in_query"], "1"), (false, false));
    }
}
