use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::auth::check_two_factor;
use super::files::{ROOT, SORTS, Trashed, icon};
use super::organize::post;
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, Options, get};
use crate::world::State;

/// These keep the memory small. They are not limits of put.io.
const CONFIG_KEYS: usize = 1111;
const CONFIG_VALUE: usize = 44_444;
pub const USER_ID: u64 = 1;
pub const MADE_UP_DATE: &str = "2026-01-05T12:00:00";

/// Signs a client in for live updates.
pub const PUSH_TOKEN: &str = "putemu-push-token";

pub const OPERATIONS: &[Operation] = &[
    get(
        "account.info",
        "/v2/account/info",
        Access::Account,
        &[
            ("download_token", OptionKind::StrictFlag),
            ("features", OptionKind::StrictFlag),
            ("intercom", OptionKind::StrictFlag),
            ("pas", OptionKind::StrictFlag),
            ("platform", OptionKind::Text),
            ("profitwell", OptionKind::StrictFlag),
            ("push_token", OptionKind::StrictFlag),
            ("sharing", OptionKind::StrictFlag),
        ],
        Evidence::Live,
        info,
    ),
    get(
        "account.settings",
        "/v2/account/settings",
        Access::Account,
        &[],
        Evidence::Live,
        settings,
    ),
    Operation {
        name: "account.settings.save",
        method: Method::Post,
        path: "/v2/account/settings",
        access: Access::Account,
        query: &[],
        form: SETTINGS,
        evidence: Evidence::Assumed,
        answer: save_settings,
    },
    get(
        "account.confirmations",
        "/v2/account/confirmation/list",
        Access::Account,
        &[("type", OptionKind::Text)],
        Evidence::Live,
        confirmations,
    ),
    get(
        "account.routes",
        "/v2/tunnel/routes",
        Access::Account,
        &[],
        Evidence::Live,
        routes,
    ),
    get(
        "account.plan",
        "/v2/payment/info",
        Access::Account,
        &[],
        Evidence::Assumed,
        plan,
    ),
    get(
        "account.ifttt",
        "/v2/ifttt-client/status",
        Access::Account,
        &[],
        Evidence::Assumed,
        ifttt,
    ),
    get(
        "rss.list",
        "/v2/rss/list",
        Access::Account,
        &[],
        Evidence::Live,
        feeds,
    ),
    post(
        "account.clear",
        "/v2/account/clear",
        &[],
        CLEARED,
        Evidence::Assumed,
        clear,
    ),
    get(
        "config",
        "/v2/config",
        Access::Account,
        &[],
        Evidence::Live,
        config,
    ),
    Operation {
        name: "config.save",
        method: Method::Put,
        path: "/v2/config",
        access: Access::Account,
        query: &[],
        form: &[("config", OptionKind::Text)],
        evidence: Evidence::Documented,
        answer: save_config,
    },
    get(
        "config.get",
        "/v2/config/{key}",
        Access::Account,
        &[],
        Evidence::Live,
        config_value,
    ),
    Operation {
        name: "config.set",
        method: Method::Put,
        path: "/v2/config/{key}",
        access: Access::Account,
        query: &[],
        form: &[("value", OptionKind::Text)],
        evidence: Evidence::Assumed,
        answer: set_config,
    },
    Operation {
        name: "config.delete",
        method: Method::Delete,
        path: "/v2/config/{key}",
        access: Access::Account,
        query: &[],
        form: &[],
        evidence: Evidence::Assumed,
        answer: delete_config,
    },
    get(
        "media.avatar",
        "/avatars/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
        icon,
    ),
];

const CLEARED: Options = &[
    ("active_transfers", OptionKind::Flag),
    ("files", OptionKind::Flag),
    ("finished_transfers", OptionKind::Flag),
    ("friends", OptionKind::Flag),
    ("history", OptionKind::Flag),
    ("rss_feeds", OptionKind::Flag),
    ("rss_logs", OptionKind::Flag),
    ("trash", OptionKind::Flag),
];

/// What the user pays for.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub status: Status,
    pub days_until_files_are_deleted: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Active,
    Inactive,
    Stranger,
}
const SETTINGS: Options = &[
    ("beta_user", OptionKind::Flag),
    ("callback_url", OptionKind::Text),
    ("dark_theme", OptionKind::Flag),
    ("default_download_folder", OptionKind::Number),
    ("diagnostics_enabled", OptionKind::Flag),
    ("dont_autoselect_subtitles", OptionKind::Flag),
    ("fluid_layout", OptionKind::Flag),
    ("hide_subtitles", OptionKind::Flag),
    ("history_enabled", OptionKind::Flag),
    ("is_invisible", OptionKind::Flag),
    ("locale", OptionKind::Text),
    ("login_mails_enabled", OptionKind::Flag),
    ("next_episode", OptionKind::Flag),
    ("played_threshold_percent", OptionKind::Number),
    ("product_analytics_enabled", OptionKind::Flag),
    ("pushover_token", OptionKind::Text),
    ("show_optimistic_usage", OptionKind::Flag),
    ("sort_by", OptionKind::OneOf(&SORTS)),
    ("start_from", OptionKind::Flag),
    ("subtitle_languages", OptionKind::Text),
    ("theater_mode", OptionKind::Flag),
    ("theme", OptionKind::OneOf(&["dark", "light", "auto"])),
    ("transfer_sort_by", OptionKind::Text),
    ("trash_enabled", OptionKind::Flag),
    ("tunnel_route_name", OptionKind::Text),
    ("two_factor_enabled", OptionKind::Text),
    ("use_private_download_ip", OptionKind::Flag),
    ("use_start_from", OptionKind::Flag),
    ("video_player", OptionKind::Text),
];

#[derive(Debug)]
pub struct Account {
    pub plan: Plan,
    pub username: String,
    pub mail: String,
    pub disk_size: u64,
    pub settings: Map<String, Value>,
    pub config: Map<String, Value>,
}

impl Account {
    pub fn sample() -> Self {
        let object = |value: Value| match value {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        Self {
            plan: Plan::default(),
            username: "robin".to_owned(),
            mail: "robin@example.com".to_owned(),
            disk_size: 111_222_333_444,
            settings: object(json!({
                "beta_user": false,
                "callback_url": "",
                "dark_theme": false,
                "default_download_folder": 0,
                "diagnostics_enabled": false,
                "dont_autoselect_subtitles": false,
                "fluid_layout": false,
                "hide_subtitles": false,
                "history_enabled": true,
                "is_invisible": false,
                "locale": null,
                "login_mails_enabled": true,
                "next_episode": true,
                "played_threshold_percent": 83,
                "product_analytics_enabled": false,
                "pushover_token": "",
                "show_optimistic_usage": false,
                "sort_by": "NAME_ASC",
                "start_from": true,
                "subtitle_languages": ["eng", null],
                "theater_mode": false,
                "theme": "auto",
                "transfer_sort_by": null,
                "trash_enabled": true,
                "tunnel_route_name": "default",
                "two_factor_enabled": false,
                "use_private_download_ip": false,
                "use_start_from": true,
                "video_player": null,
            })),
            config: object(json!({ "autoplay_next_video": true })),
        }
    }
}

impl Account {
    pub fn is_on(&self, setting: &str) -> bool {
        self.settings.get(setting) == Some(&json!(true))
    }

    /// Clients read this error when a user turned resume off on another device.
    pub fn saves_positions(&self) -> Result<(), ApiError> {
        if self.is_on("use_start_from") {
            return Ok(());
        }
        let message = "The account saves no positions";
        Err(ApiError::new(400, "FEATURE_DISABLED", message))
    }
}

fn settings(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "settings": state.account.settings }))
}

/// Reads each setting with the type that it has now, as JSON or as a form.
fn save_settings(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let is_kept = |name: &String| SETTINGS.iter().any(|(known, _)| known == name);
    let dropped: Vec<_> = call.form.keys().filter(|name| !is_kept(name)).collect();
    if !dropped.is_empty() {
        let message = format!("putemu does not change {dropped:?} yet");
        return Err(ApiError::unknown(message));
    }
    let mut changed = Map::new();
    if let Some(is_on) = new_two_factor(state, call)? {
        changed.insert("two_factor_enabled".to_owned(), json!(is_on));
    }
    for (name, kind) in SETTINGS {
        let Some(text) = call
            .form
            .get(*name)
            .filter(|_| *name != "two_factor_enabled")
        else {
            continue;
        };
        let invalid = || ApiError::new(400, "INVALID_VALUE", format!("Invalid value for {name}"));
        // An unrecognized flag must not erase history.
        if *name == "history_enabled" && !kind.accepts(text) {
            return Err(invalid());
        }
        let value = match (kind, call.json.get(*name)) {
            (OptionKind::Flag, Some(value)) if value.is_boolean() => value.clone(),
            (OptionKind::Flag, None) => json!(kind.is_on(text)),
            (OptionKind::Number, _) => json!(text.parse::<u64>().map_err(|_| invalid())?),
            (OptionKind::OneOf(known), _) if known.contains(&text.as_str()) => json!(text),
            (OptionKind::Text, Some(value)) => value.clone(),
            (OptionKind::Text, None) if *name == "subtitle_languages" => {
                let codes = text.split(',').filter(|code| !code.is_empty());
                json!(codes.collect::<Vec<_>>())
            }
            (OptionKind::Text, None) => json!(text),
            _ => return Err(invalid()),
        };
        if *name == "played_threshold_percent" && value.as_u64() > Some(100) {
            return Err(invalid());
        }
        if *name == "callback_url" && !value.as_str().is_some_and(valid_callback) {
            return Err(ApiError::new(
                400,
                "INVALID_CALLBACK_URL",
                "Invalid callback URL",
            ));
        }
        changed.insert((*name).to_owned(), value);
    }
    if changed.get("start_from") == Some(&json!(false)) {
        state.files.clear_positions();
    }
    if changed.get("history_enabled") == Some(&json!(false)) {
        state.history.clear();
    }
    state.account.settings.extend(changed);
    ok(json!({}))
}

fn valid_callback(text: &str) -> bool {
    text.is_empty()
        || text.parse::<axum::http::Uri>().is_ok_and(|url| {
            matches!(url.scheme_str(), Some("http" | "https"))
                && url.host().is_some_and(|host| !host.is_empty())
        })
}

/// Changes only with a code. A client can also send the value back as it is.
fn new_two_factor(state: &State, call: &Call<'_>) -> Result<Option<bool>, ApiError> {
    let Some(text) = call.form.get("two_factor_enabled") else {
        return Ok(None);
    };
    if let Some(Value::Object(wanted)) = call.json.get("two_factor_enabled") {
        let code = wanted.get("code").and_then(Value::as_str);
        check_two_factor(code.unwrap_or_default())?;
        return Ok(Some(wanted.get("enable") == Some(&json!(true))));
    }
    if OptionKind::Flag.is_on(text) == state.account.is_on("two_factor_enabled") {
        return Ok(None);
    }
    let message = "putemu changes two-factor only with a code, as JSON";
    Err(ApiError::unknown(message.to_owned()))
}

fn confirmations(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "confirmations": [] }))
}

fn routes(_: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let host = call.base.trim_start_matches("http://");
    let route = json!({ "description": "Default", "hosts": [host], "name": "default" });
    ok(json!({ "routes": [route] }))
}

/// The web app asks on every screen. The sample account has no plan, and
/// `putemu` knows nothing else about payments.
fn plan(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({
        "expiration_date": null,
        "extend_30": null,
        "extend_365": null,
        "has_pending_payment": false,
        "last_payment": null,
        "pending_bitpay": null,
        "plan": null,
    }))
}

fn feeds(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "feeds": [] }))
}

fn ifttt(_: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "enabled": false }))
}

fn clear(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    if call.flag("files") {
        let files = state.files.children(ROOT);
        let ids: Vec<_> = files.into_iter().map(|file| file.id).collect();
        for id in ids {
            state.files.remove(id);
        }
    }
    if call.flag("trash") {
        state.files.empty_trash();
    }
    if call.flag("history") {
        state.history.clear();
    }
    state.transfers.clear(
        call.flag("active_transfers"),
        call.flag("finished_transfers"),
    );
    if call.flag("friends") {
        state.sharing.friends.clear();
    }
    ok(json!({}))
}

fn config(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "config": state.account.config }))
}

fn save_config(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    if call.json.is_null() {
        return Err(ApiError::unknown(
            "putemu reads a config only as JSON".to_owned(),
        ));
    }
    let config = call.json.get("config").and_then(Value::as_object);
    let config = config.ok_or_else(|| ApiError::invalid_value("config"))?;
    replace_config(state, config.clone())
}

fn replace_config(state: &mut State, config: Map<String, Value>) -> Result<Reply, ApiError> {
    let mut values = config.values();
    let is_large = values.any(|value| value.to_string().len() > CONFIG_VALUE);
    if is_large || config.len() > CONFIG_KEYS {
        let message = "putemu keeps no config of this size";
        return Err(ApiError::new(413, "PUTEMU_TOO_LARGE", message));
    }
    state.account.config = config;
    ok(json!({}))
}

fn config_value(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "value": state.account.config.get(call.key()) }))
}

fn set_config(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let value = call
        .json
        .get("value")
        .ok_or_else(|| ApiError::invalid_value("value"))?;
    let mut config = state.account.config.clone();
    config.insert(call.key().to_owned(), value.clone());
    replace_config(state, config)
}

fn delete_config(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    state.account.config.remove(call.key());
    ok(json!({}))
}

fn info(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let account = &state.account;
    let used = state
        .files
        .get(ROOT)
        .map_or(0, |root| state.files.size(root));
    let files_will_be_deleted_at = account.plan.days_until_files_are_deleted.map(|days| {
        let date = call.now + SignedDuration::from_hours(24 * i64::from(days));
        date.strftime("%Y-%m-%dT%H:%M:%S").to_string()
    });
    let mut info = json!({
        "account_active": account.plan.status == Status::Active,
        "account_status": account.plan.status,
        "avatar_url": format!("{}/avatars/{}.png", call.base, account.username),
        "can_create_sub_account": false,
        "disk": {
            "avail": account.disk_size.saturating_sub(used),
            "size": account.disk_size,
            "used": used,
        },
        "family_owner": account.username,
        "files_will_be_deleted_at": files_will_be_deleted_at,
        "is_eligible_for_friend_invitation": false,
        "is_sub_account": false,
        "mail": account.mail,
        "monthly_bandwidth_usage": 0,
        "password_last_changed_at": null,
        "private_download_host_ip": null,
        "settings": account.settings,
        "trash_size": state.files.trash().iter().map(Trashed::size).sum::<u64>(),
        "user_id": USER_ID,
        "username": account.username,
        "warnings": {},
    });
    if call.flag("download_token") {
        info["download_token"] = json!(call.setup.download_token);
    }
    if call.flag("features") {
        info["features"] = json!({});
    }
    if call.flag("intercom") {
        info["user_hash"] = json!("putemu-user-hash");
    }
    if call.flag("profitwell") {
        info["paddle_user_id"] = Value::Null;
    }
    if call.flag("push_token") {
        info["push_token"] = json!(PUSH_TOKEN);
    }
    if call.flag("pas") {
        info["pas"] = json!({ "user_hash": "putemu-user-hash" });
    }
    ok(json!({ "info": info }))
}
