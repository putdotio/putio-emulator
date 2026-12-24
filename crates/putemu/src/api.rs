use jiff::Timestamp;
use serde_json::{Value, json};

use crate::area::auth::Session;
use crate::operation::{Access, Operation, PathValues, Values};
use crate::world::World;

#[derive(Debug)]
pub struct Call<'a> {
    pub operation: &'static Operation,
    pub path: PathValues,
    pub query: Values,
    pub form: Values,
    /// The body when it is JSON, with the types that `form` does not keep.
    pub json: Value,
    pub session: Option<Session>,
    /// The address that the client used, so links in the reply work for it.
    pub base: &'a str,
    pub now: Timestamp,
}

#[derive(Debug)]
pub enum Reply {
    Json(Value),
    Redirect(String),
    Text {
        content_type: &'static str,
        text: String,
        download_name: Option<String>,
        cache_control: Option<&'static str>,
    },
    Content {
        content_type: &'static str,
        bytes: &'static [u8],
        name: Option<String>,
    },
}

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

    fn unauthorized() -> Self {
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

pub fn answer(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    match (call.operation.access, &call.session) {
        (Access::Public, _)
        | (Access::Account, Some(Session::Account { .. }))
        | (Access::Media | Access::Subtitle, Some(_)) => {}
        (Access::Account, Some(Session::Download)) => {
            return Err(ApiError::not_understood(401, "invalid_scope"));
        }
        (Access::Media, None) => {
            let message = "You have to login with proper credentials";
            return Err(ApiError::new(401, "Unauthorized", message));
        }
        (Access::Account | Access::Subtitle, None) => return Err(ApiError::unauthorized()),
    }
    (call.operation.answer)(world, call)
}

impl Call<'_> {
    pub fn key(&self) -> &str {
        self.path.text.first().map_or("", String::as_str)
    }

    pub fn flag(&self, name: &str) -> bool {
        let known = self
            .operation
            .query
            .iter()
            .find(|(known, _)| *known == name);
        known.is_some_and(|(_, kind)| self.query.get(name).is_some_and(|value| kind.is_on(value)))
    }
}

pub fn ok(mut body: Value) -> Result<Reply, ApiError> {
    body["status"] = json!("OK");
    Ok(Reply::Json(body))
}
