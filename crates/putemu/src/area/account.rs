use jiff::SignedDuration;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::files::{ROOT, icon};
use crate::api::{ApiError, Call, Reply, ok};
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::State;

/// These keep the memory small. They are not limits of put.io.
const CONFIG_KEYS: usize = 1000;
const CONFIG_VALUE: usize = 50_000;
pub const USER_ID: u64 = 1;

pub const OPERATIONS: &[Operation] = &[
    get(
        "account.info",
        "/v2/account/info",
        Access::Account,
        &[
            ("download_token", OptionKind::StrictFlag),
            ("features", OptionKind::StrictFlag),
            ("pas", OptionKind::StrictFlag),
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
    get(
        "config",
        "/v2/config",
        Access::Account,
        &[],
        Evidence::Live,
        config,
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
            disk_size: 100_000_000_000,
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
                "played_threshold_percent": 95,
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

fn settings(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "settings": state.account.settings }))
}

fn config(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "config": state.account.config }))
}

fn set_config(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let value = call
        .json
        .get("value")
        .ok_or_else(|| ApiError::invalid_value("value"))?;
    let config = &mut state.account.config;
    let is_full = config.len() >= CONFIG_KEYS && !config.contains_key(call.key());
    if is_full || value.to_string().len() > CONFIG_VALUE {
        let message = "putemu keeps no config of this size";
        return Err(ApiError::new(413, "PUTEMU_TOO_LARGE", message));
    }
    config.insert(call.key().to_owned(), value.clone());
    ok(json!({}))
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
        "trash_size": 0,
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
    if call.flag("pas") {
        info["pas"] = json!({ "user_hash": "putemu-user-hash" });
    }
    ok(json!({ "info": info }))
}
