use std::collections::{BTreeMap, BTreeSet};

use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::account::{MADE_UP_DATE, USER_ID};
use super::files::{icon, time_text};
use super::organize::post;
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::{Setup, State};

/// The public API documentation names this time.
const CODE_LIFE: SignedDuration = SignedDuration::from_mins(60);

pub const PASSWORD: &str = "putemu-password";
pub const TWO_FACTOR_CODE: &str = "123456";
pub const RESET_KEY: &str = "putemu-reset-key";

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
    post(
        "auth.code.link",
        "/v2/oauth2/oob/code",
        &[],
        &[("code", OptionKind::Text)],
        Evidence::Assumed,
        link_device,
    ),
    get(
        "auth.token.validate",
        "/v2/oauth2/validate",
        Access::Public,
        &[],
        Evidence::Live,
        validate,
    ),
    Operation {
        name: "auth.login",
        method: Method::Put,
        path: "/v2/oauth2/authorizations/clients/{client}",
        access: Access::Public,
        query: &[
            ("callback_url", OptionKind::Text),
            ("client_name", OptionKind::Text),
            ("client_secret", OptionKind::Text),
        ],
        form: &[],
        evidence: Evidence::Assumed,
        answer: login,
    },
    Operation {
        access: Access::Public,
        ..post(
            "auth.two-factor.verify",
            "/v2/two_factor/verify/totp",
            &[],
            &[("code", OptionKind::Text)],
            Evidence::Assumed,
            verify_code,
        )
    },
    post(
        "auth.two-factor.generate",
        "/v2/two_factor/generate/totp",
        &[],
        &[],
        Evidence::Assumed,
        generate_codes,
    ),
    get(
        "auth.two-factor.recovery-codes",
        "/v2/two_factor/recovery_codes",
        Access::Account,
        &[],
        Evidence::Assumed,
        recovery_codes,
    ),
    post(
        "auth.two-factor.recovery-codes.refresh",
        "/v2/two_factor/recovery_codes/refresh",
        &[],
        &[],
        Evidence::Assumed,
        refresh_recovery_codes,
    ),
    Operation {
        access: Access::Public,
        ..post(
            "auth.password.forgot",
            "/v2/registration/password/forgot",
            &[],
            &[("mail", OptionKind::Text)],
            Evidence::Assumed,
            forgot_password,
        )
    },
    Operation {
        access: Access::Public,
        ..post(
            "auth.password.reset",
            "/v2/registration/password/reset",
            &[],
            &[("key", OptionKind::Text), ("password", OptionKind::Text)],
            Evidence::Assumed,
            reset_password,
        )
    },
    post(
        "auth.logout",
        "/v2/oauth/grants/logout",
        &[],
        &[],
        Evidence::Assumed,
        logout,
    ),
    get(
        "auth.apps",
        "/v2/oauth/grants/",
        Access::Account,
        &[],
        Evidence::Live,
        apps,
    ),
    get(
        "auth.apps.short-path",
        "/v2/oauth/grants",
        Access::Account,
        &[],
        Evidence::Live,
        apps,
    ),
    post(
        "auth.apps.revoke",
        "/v2/oauth/grants/{id}/delete",
        &[],
        &[],
        Evidence::Assumed,
        revoke_app,
    ),
    get(
        "auth.apps.icon",
        "/v2/oauth/apps/{id}/icon",
        Access::Account,
        &[],
        Evidence::Assumed,
        icon,
    ),
    get(
        "auth.apps.popular",
        "/v2/oauth/apps/popular",
        Access::Account,
        &[],
        Evidence::Live,
        popular_apps,
    ),
    get(
        "auth.sessions",
        "/v2/oauth/clients/",
        Access::Account,
        &[],
        Evidence::Live,
        sessions,
    ),
    get(
        "auth.sessions.short-path",
        "/v2/oauth/clients",
        Access::Account,
        &[],
        Evidence::Live,
        sessions,
    ),
    post(
        "auth.sessions.revoke",
        "/v2/oauth/clients/{id}/delete",
        &[],
        &[],
        Evidence::Assumed,
        revoke_session,
    ),
    post(
        "auth.sessions.revoke-all",
        "/v2/oauth/clients/delete-all",
        &[],
        &[],
        Evidence::Assumed,
        revoke_other_sessions,
    ),
];

/// Who is signed in, and the device codes that wait.
#[derive(Debug)]
pub struct Auth {
    password: String,
    /// The id of a login is its place in this list, from 1. The first one is
    /// the token that the world starts with.
    logins: Vec<Login>,
    codes: BTreeMap<String, Code>,
    /// How many codes there were, so that no later one repeats a used one.
    codes_given: u64,
    recovery: RecoveryCodes,
}

/// Each code signs in once.
#[derive(Debug)]
struct RecoveryCodes {
    set: u64,
    created_at: String,
    used_at: [Option<String>; 4],
}

impl RecoveryCodes {
    fn new(set: u64, created_at: String) -> Self {
        Self {
            set,
            created_at,
            used_at: Default::default(),
        }
    }

    fn texts(&self) -> impl Iterator<Item = String> + use<> {
        let first = self.set * 4 + 1;
        (first..first + 4).map(|number| format!("code-{:04}", number % 10_000))
    }

    fn replace(&mut self, now: Timestamp) {
        *self = Self::new(self.set + 1, time_text(now));
    }

    fn spend(&mut self, code: &str, now: Timestamp) -> bool {
        let place = self.texts().position(|text| text == code);
        let used_at = place.and_then(|place| self.used_at.get_mut(place));
        match used_at {
            Some(used_at @ None) => {
                *used_at = Some(time_text(now));
                true
            }
            _ => false,
        }
    }

    fn json(&self) -> Value {
        let codes: Vec<_> = self
            .texts()
            .zip(&self.used_at)
            .map(|(code, used_at)| json!({ "code": code, "used_at": used_at }))
            .collect();
        json!({ "codes": codes, "created_at": self.created_at })
    }
}

#[derive(Debug)]
struct Login {
    token: String,
    app_id: u64,
    client_name: String,
    created_at: String,
    last_used_at: Option<String>,
    state: LoginState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoginState {
    NeedsCode,
    Active,
    SignedOut,
}

#[derive(Debug)]
struct Code {
    given_at: Timestamp,
    app_id: u64,
    client_name: String,
    token: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Session {
    Account {
        token_id: u64,
    },
    /// Signed in with a password. Only a two-factor code helps from here.
    TwoFactor {
        token_id: u64,
    },
    Download,
    /// A public link that has not ended. It opens only what the link names.
    Guest {
        link: u64,
    },
}

impl Default for Auth {
    fn default() -> Self {
        Self {
            password: PASSWORD.to_owned(),
            logins: vec![Login {
                token: String::new(),
                app_id: 1,
                client_name: "putemu".to_owned(),
                created_at: MADE_UP_DATE.to_owned(),
                last_used_at: None,
                state: LoginState::Active,
            }],
            codes: BTreeMap::new(),
            codes_given: 0,
            recovery: RecoveryCodes::new(0, MADE_UP_DATE.to_owned()),
        }
    }
}

impl Auth {
    pub fn create_code(
        &mut self,
        setup: &Setup,
        now: Timestamp,
        app_id: u64,
        client_name: &str,
    ) -> String {
        let code = code_text(setup.number * 1_000_000 + self.codes_given);
        self.codes_given += 1;
        let waiting = Code {
            given_at: now,
            app_id,
            client_name: client_name.to_owned(),
            token: None,
        };
        self.codes.insert(code.clone(), waiting);
        if setup.options.approve_codes {
            self.approve(setup, now, &code);
        }
        code
    }

    /// Does what the link page does. Returns false for a code it never gave out.
    pub fn approve(&mut self, setup: &Setup, now: Timestamp, code: &str) -> bool {
        let Some(waiting) = self.waiting(code, now) else {
            return false;
        };
        if waiting.token.is_none() {
            let (app_id, name) = (waiting.app_id, waiting.client_name.clone());
            let token = self.sign_in(setup, now, app_id, &name, LoginState::Active);
            if let Some(code) = self.codes.get_mut(code) {
                code.token = Some(token);
            }
        }
        true
    }

    fn sign_in(
        &mut self,
        setup: &Setup,
        now: Timestamp,
        app_id: u64,
        name: &str,
        state: LoginState,
    ) -> String {
        let token = format!("{}-{}", setup.token, self.logins.len() + 1);
        self.logins.push(Login {
            token: token.clone(),
            app_id,
            client_name: name.to_owned(),
            created_at: time_text(now),
            last_used_at: None,
            state,
        });
        token
    }

    fn waiting(&self, code: &str, now: Timestamp) -> Option<&Code> {
        self.codes
            .get(code)
            .filter(|code| now.duration_since(code.given_at) < CODE_LIFE)
    }

    /// `None` for a code that is unknown, old or used, `Some(None)` while nobody approved
    /// it. The token comes once, also when its reply gets lost.
    fn take_token(&mut self, code: &str, now: Timestamp) -> Option<Option<String>> {
        let token = self.waiting(code, now)?.token.clone();
        if token.is_some() {
            self.codes.remove(code);
        }
        Some(token)
    }

    pub fn session(&self, setup: &Setup, token: &str) -> Option<Session> {
        if token == setup.download_token {
            return Some(Session::Download);
        }
        let index = if token == setup.token {
            0
        } else {
            let mut others = self.logins.iter().skip(1);
            others.position(|login| login.token == token)? + 1
        };
        let token_id = index as u64 + 1;
        match self.logins.get(index)?.state {
            LoginState::Active => Some(Session::Account { token_id }),
            LoginState::NeedsCode => Some(Session::TwoFactor { token_id }),
            LoginState::SignedOut => None,
        }
    }

    /// Remembers when a login was used. The download token is not a login.
    pub fn mark_used(&mut self, session: &Session, now: Timestamp) {
        let (Session::Account { token_id } | Session::TwoFactor { token_id }) = session else {
            return;
        };
        if let Some(login) = self.logins.get_mut(*token_id as usize - 1) {
            login.last_used_at = Some(time_text(now));
        }
    }

    fn active(&self) -> impl Iterator<Item = (u64, &Login)> {
        (1..)
            .zip(&self.logins)
            .filter(|(_, login)| login.state == LoginState::Active)
    }

    fn sign_out(&mut self, is_chosen: impl Fn(u64, &Login) -> bool) {
        for (id, login) in (1..).zip(&mut self.logins) {
            if is_chosen(id, login) {
                login.state = LoginState::SignedOut;
            }
        }
    }
}

fn client_name<'a>(call: &'a Call<'_>) -> &'a str {
    call.query
        .get("client_name")
        .map_or("Made-up app", String::as_str)
}

fn token_id(call: &Call<'_>) -> u64 {
    match call.session {
        Some(Session::Account { token_id } | Session::TwoFactor { token_id }) => token_id,
        _ => 0,
    }
}

fn field<'a>(call: &'a Call<'_>, name: &str) -> &'a str {
    call.form.get(name).map_or("", String::as_str)
}

fn create_code(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let app_id = call.query.get("app_id").and_then(|id| id.parse().ok());
    let app_id = app_id
        .filter(|id| *id > 0)
        .ok_or_else(|| ApiError::invalid_value("app_id"))?;
    let code = state
        .auth
        .create_code(call.setup, call.now, app_id, client_name(call));
    let qr_code_url = format!("{}/v2/oauth2/oob/qr/{code}", call.base);
    ok(json!({ "code": code, "qr_code_url": qr_code_url }))
}

fn check_code(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let token = state
        .auth
        .take_token(call.key(), call.now)
        .ok_or_else(ApiError::not_found)?;
    ok(json!({ "oauth_token": token }))
}

fn link_device(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let code = field(call, "code").to_uppercase();
    let waiting = state.auth.waiting(&code, call.now);
    let waiting = waiting.ok_or_else(ApiError::not_found)?;
    let app = app_json(waiting.app_id, &waiting.client_name);
    state.auth.approve(call.setup, call.now, &code);
    ok(json!({ "app": app }))
}

fn validate(_: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let scope = match call.session {
        Some(Session::Account { .. }) => "default",
        Some(Session::TwoFactor { .. }) => "two_factor",
        _ => {
            return Ok(Reply::Json(json!({
                "result": false, "token_id": null, "token_scope": null, "user_id": null,
            })));
        }
    };
    Ok(Reply::Json(json!({
        "result": true, "token_id": token_id(call), "token_scope": scope, "user_id": USER_ID,
    })))
}

/// Knows one user, by name or mail address.
fn login(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let given = call.header("authorization").and_then(basic);
    let (user, password) = given.ok_or_else(ApiError::unauthorized)?;
    let account = &state.account;
    if ![&account.username, &account.mail].contains(&&user) || password != state.auth.password {
        return Err(ApiError::unauthorized());
    }
    let next = if account.is_on("two_factor_enabled") {
        LoginState::NeedsCode
    } else {
        LoginState::Active
    };
    let app = call.key().parse().unwrap_or(1);
    let token = state
        .auth
        .sign_in(call.setup, call.now, app, client_name(call), next);
    ok(json!({ "access_token": token, "user_id": USER_ID }))
}

/// The name and the password of a `Basic` header.
fn basic(header: &str) -> Option<(String, String)> {
    let (scheme, text) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let text = String::from_utf8(base64(text)?).ok()?;
    let (user, password) = text.split_once(':')?;
    Some((user.to_owned(), password.to_owned()))
}

pub fn base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let (mut value, mut bits) = (0_u32, 0);
    for sign in text.trim_end_matches('=').bytes() {
        let digit = match sign {
            b'A'..=b'Z' => sign - b'A',
            b'a'..=b'z' => sign - b'a' + 26,
            b'0'..=b'9' => sign - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        value = (value << 6) | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((value >> bits) as u8);
            value &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

pub fn check_two_factor(code: &str) -> Result<(), ApiError> {
    if code == TWO_FACTOR_CODE {
        return Ok(());
    }
    let message = "The code is not valid";
    Err(ApiError::new(400, "invalid_code", message))
}

fn verify_code(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let Some(Session::TwoFactor { token_id }) = call.session else {
        return Err(ApiError::not_understood(401, "invalid_scope"));
    };
    let code = field(call, "code");
    if !code.contains('-') {
        check_two_factor(code)?;
    } else if !state.auth.recovery.spend(code, call.now) {
        let message = "There is no such recovery code";
        return Err(ApiError::new(400, "code_not_found", message));
    }
    let index = token_id as usize - 1;
    let old = state.auth.logins.get(index);
    let (app, name) = old.map_or((1, String::new()), |old| {
        (old.app_id, old.client_name.clone())
    });
    state.auth.sign_out(|id, _| id == token_id);
    let token = state
        .auth
        .sign_in(call.setup, call.now, app, &name, LoginState::Active);
    ok(json!({ "token": token, "user_id": USER_ID }))
}

fn generate_codes(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state.auth.recovery.replace(call.now);
    ok(json!({
        "recovery_codes": state.auth.recovery.json(),
        "secret": "PUTEMU",
        "uri": "otpauth://totp/putemu:robin?secret=PUTEMU&issuer=putemu",
    }))
}

fn recovery_codes(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "recovery_codes": state.auth.recovery.json() }))
}

fn refresh_recovery_codes(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state.auth.recovery.replace(call.now);
    recovery_codes(state, call)
}

/// `putemu` sends no mail and answers every address the same way. The key of the link is
/// always `RESET_KEY`.
fn forgot_password(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({}))
}

fn reset_password(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let password = field(call, "password");
    if field(call, "key") != RESET_KEY {
        let message = "The key is not valid";
        return Err(ApiError::new(400, "INVALID_PASSWORD_RESET_KEY", message));
    }
    if password.is_empty() {
        return Err(ApiError::invalid_value("password"));
    }
    state.auth.password = password.to_owned();
    let token = state
        .auth
        .sign_in(call.setup, call.now, 1, "putemu", LoginState::Active);
    ok(json!({ "access_token": token }))
}

fn logout(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let own = token_id(call);
    state.auth.sign_out(|id, _| id == own);
    ok(json!({}))
}

fn app_json(id: u64, name: &str) -> Value {
    json!({
        "description": "A made-up app",
        "has_icon": true,
        "id": id,
        "name": name,
        "website": "https://example.com",
    })
}

fn apps(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    let mut seen = BTreeSet::new();
    let apps: Vec<_> = state
        .auth
        .active()
        .filter(|(_, login)| seen.insert(login.app_id))
        .map(|(_, login)| app_json(login.app_id, &login.client_name))
        .collect();
    ok(json!({ "apps": apps }))
}

fn popular_apps(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    let mut app = app_json(2, "Made-up player");
    app["maker"] = json!("putemu");
    ok(json!({ "apps": [app] }))
}

fn revoke_app(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let app = call.path.id;
    state.auth.sign_out(|_, login| Some(login.app_id) == app);
    ok(json!({}))
}

fn sessions(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let own = token_id(call);
    let clients: Vec<_> = state
        .auth
        .active()
        .map(|(id, login)| {
            json!({
                "active": id == own,
                "app_id": login.app_id,
                "app_name": login.client_name,
                "client_name": login.client_name,
                "created_at": login.created_at,
                "id": id,
                "ip_address": "192.0.2.1",
                "last_used_at": login.last_used_at,
                "note": null,
                "user_agent": "putemu",
            })
        })
        .collect();
    ok(json!({ "clients": clients }))
}

fn revoke_session(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let chosen = call.path.id;
    state.auth.sign_out(|id, _| Some(id) == chosen);
    ok(json!({}))
}

fn revoke_other_sessions(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let own = token_id(call);
    state.auth.sign_out(|id, _| id != own);
    ok(json!({}))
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
        let code = auth.create_code(&setup, Timestamp::UNIX_EPOCH, 1, "TV");
        let now = Timestamp::UNIX_EPOCH;
        assert_eq!(auth.take_token(&code, now), Some(None));
        assert!(auth.approve(&setup, now, &code));
        assert!(auth.approve(&setup, now, &code));
        let token = auth.take_token(&code, now).flatten().unwrap();
        assert_eq!(
            auth.session(&setup, &token),
            Some(Session::Account { token_id: 2 })
        );
        assert_eq!(auth.take_token(&code, now), None);
        assert!(!auth.approve(&setup, now, "NOPE"));
    }

    #[test]
    fn a_new_code_never_repeats_a_used_one() {
        let setup = Setup::new(1, ([127, 0, 0, 1], 1).into(), Options::default());
        let mut auth = Auth::default();
        let now = Timestamp::UNIX_EPOCH;
        let first = auth.create_code(&setup, now, 1, "TV");
        let second = auth.create_code(&setup, now, 2, "Phone");
        assert!(auth.approve(&setup, now, &first));
        assert!(auth.take_token(&first, now).flatten().is_some());
        let third = auth.create_code(&setup, now, 3, "Web");
        assert_eq!(BTreeSet::from([&first, &second, &third]).len(), 3);
    }
}
