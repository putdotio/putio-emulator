use std::collections::BTreeMap;

use serde_json::json;

use super::account::USER_ID;
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Operation, OptionKind, get};
use crate::world::{Setup, State};

pub const OPERATIONS: &[Operation] = &[
    get(
        "auth.code.create",
        "/v2/oauth2/oob/code",
        Access::Public,
        &[
            ("app_id", OptionKind::Number),
            ("client_name", OptionKind::Text),
        ],
        Evidence::Documented,
        create_code,
    ),
    get(
        "auth.code.check",
        "/v2/oauth2/oob/code/{code}",
        Access::Public,
        &[],
        Evidence::Documented,
        check_code,
    ),
    get(
        "auth.token.validate",
        "/v2/oauth2/validate",
        Access::Public,
        &[],
        Evidence::Live,
        validate,
    ),
];

/// The device codes and who signed in with them.
#[derive(Debug, Default)]
pub struct Auth {
    tokens: Vec<String>,
    codes: BTreeMap<String, Code>,
}

#[derive(Debug, PartialEq, Eq)]
enum Code {
    Waiting,
    Approved { token: String },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Session {
    Account { token_id: u64 },
    Download,
}

impl Auth {
    pub fn create_code(&mut self, setup: &Setup) -> String {
        let code = code_text(setup.number * 1_000_000 + self.codes.len() as u64);
        self.codes.insert(code.clone(), Code::Waiting);
        if setup.options.approve_codes {
            self.approve(setup, &code);
        }
        code
    }

    /// Does what the link page does. Returns false for a code it never gave out.
    pub fn approve(&mut self, setup: &Setup, code: &str) -> bool {
        let Some(state) = self.codes.get_mut(code) else {
            return false;
        };
        if *state == Code::Waiting {
            let token = format!("{}-{}", setup.token, self.tokens.len() + 2);
            self.tokens.push(token.clone());
            *state = Code::Approved { token };
        }
        true
    }

    /// `None` for an unknown code, `Some(None)` while nobody approved it.
    pub fn code_token(&self, code: &str) -> Option<Option<&str>> {
        self.codes.get(code).map(|state| match state {
            Code::Waiting => None,
            Code::Approved { token } => Some(token.as_str()),
        })
    }

    pub fn session(&self, setup: &Setup, token: &str) -> Option<Session> {
        if token == setup.download_token {
            return Some(Session::Download);
        }
        if token == setup.token {
            return Some(Session::Account { token_id: 1 });
        }
        let index = self.tokens.iter().position(|known| known == token)?;
        Some(Session::Account {
            token_id: index as u64 + 2,
        })
    }
}

fn create_code(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let code = state.auth.create_code(call.setup);
    let qr_code_url = format!("{}/v2/oauth2/oob/qr/{code}", call.base);
    ok(json!({ "code": code, "qr_code_url": qr_code_url }))
}

fn check_code(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let token = state
        .auth
        .code_token(call.key())
        .ok_or_else(ApiError::not_found)?;
    ok(json!({ "oauth_token": token }))
}

fn validate(_: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Json(match call.session {
        Some(Session::Account { token_id }) => json!({
            "result": true, "token_id": token_id, "token_scope": "default", "user_id": USER_ID,
        }),
        _ => json!({
            "result": false, "token_id": null, "token_scope": null, "user_id": null,
        }),
    }))
}

/// Six letters that differ for every code and stay the same on every run.
fn code_text(number: u64) -> String {
    const LETTERS: u64 = 26;
    const CODES: u64 = LETTERS.pow(6);
    let mut value = (number * 7_368_787 + 123_456_789) % CODES;
    let mut text = String::new();
    for _ in 0..6 {
        text.push(char::from(b'A' + (value % LETTERS) as u8));
        value /= LETTERS;
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::world::Options;

    #[test]
    fn codes_do_not_repeat() {
        let codes: BTreeSet<_> = (0..10_000).map(code_text).collect();
        assert_eq!(codes.len(), 10_000);
    }

    #[test]
    fn a_code_gives_one_token_after_approval() {
        let setup = Setup::new(1, ([127, 0, 0, 1], 1).into(), Options::default());
        let mut auth = Auth::default();
        let code = auth.create_code(&setup);
        assert_eq!(auth.code_token(&code), Some(None));
        assert!(auth.approve(&setup, &code));
        let token = auth.code_token(&code).flatten().map(str::to_owned).unwrap();
        assert!(auth.approve(&setup, &code));
        assert_eq!(auth.code_token(&code).flatten(), Some(token.as_str()));
        assert_eq!(
            auth.session(&setup, &token),
            Some(Session::Account { token_id: 2 })
        );
        assert!(!auth.approve(&setup, "NOPE"));
        assert_eq!(auth.code_token("NOPE"), None);
    }
}
