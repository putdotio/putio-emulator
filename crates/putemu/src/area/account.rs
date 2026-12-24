use serde_json::{Map, Value, json};

use super::auth::DOWNLOAD_TOKEN;
use super::files::ROOT;
use crate::api::{ApiError, Call, Reply, ok};
use crate::media;
use crate::operation::{Access, Evidence, Method, Operation, OptionKind, get};
use crate::world::World;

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
        avatar,
    ),
];

#[derive(Debug)]
pub struct Account {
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

fn settings(world: &mut World, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "settings": world.account.settings }))
}

fn config(world: &mut World, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "config": world.account.config }))
}

fn set_config(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let value = call
        .json
        .get("value")
        .ok_or_else(|| ApiError::invalid_value("value"))?;
    world
        .account
        .config
        .insert(call.key().to_owned(), value.clone());
    ok(json!({}))
}

fn delete_config(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    world.account.config.remove(call.key());
    ok(json!({}))
}

fn avatar(_: &mut World, _: &Call<'_>) -> Result<Reply, ApiError> {
    Ok(Reply::Content {
        content_type: "image/png",
        bytes: media::ICON,
        name: None,
    })
}

fn info(world: &mut World, call: &Call<'_>) -> Result<Reply, ApiError> {
    let account = &world.account;
    let used = world
        .files
        .get(ROOT)
        .map_or(0, |root| world.files.size(root));
    let mut info = json!({
        "account_active": true,
        "account_status": "active",
        "avatar_url": format!("{}/avatars/{}.png", call.base, account.username),
        "can_create_sub_account": false,
        "disk": {
            "avail": account.disk_size.saturating_sub(used),
            "size": account.disk_size,
            "used": used,
        },
        "family_owner": account.username,
        "files_will_be_deleted_at": null,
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
        info["download_token"] = json!(DOWNLOAD_TOKEN);
    }
    if call.flag("features") {
        info["features"] = json!({});
    }
    if call.flag("pas") {
        info["pas"] = json!({ "user_hash": "putemu-user-hash" });
    }
    ok(json!({ "info": info }))
}
