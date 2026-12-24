use serde_json::json;

use crate::compare::{FLAG_VALUES, Known, Questions, types};
use crate::guard::{Allowed, Effect};
use crate::side::{Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/account/info", Effect::Reads),
    ("GET", "/v2/account/settings", Effect::Reads),
    ("GET", "/v2/account/confirmation/list", Effect::Reads),
    ("GET", "/v2/tunnel/routes", Effect::Reads),
    ("GET", "/v2/transfers/count", Effect::Reads),
    ("GET", "/v2/rss/list", Effect::Reads),
    ("GET", "/v2/config", Effect::Reads),
    ("GET", "/v2/config/{}", Effect::Reads),
];

pub const KNOWN: &[Known] = &[];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    for (name, token) in [("a wrong", Token::Is("nope")), ("no", Token::None)] {
        ask.send(
            &format!("account with {name} token"),
            "GET",
            "/v2/account/info",
            token,
            &[],
        )?;
    }
    ask.shape("account", "/v2/account/info")?;
    for option in [
        "download_token",
        "features",
        "intercom",
        "pas",
        "profitwell",
        "push_token",
        "sharing",
    ] {
        for value in FLAG_VALUES {
            let query = format!("{option}={value}");
            let path = format!("/v2/account/info?{query}");
            ask.shape(&format!("account + {query}"), &path)?;
        }
    }
    ask.shape("account + platform", "/v2/account/info?platform=web")?;
    ask.shape("confirmations", "/v2/account/confirmation/list")?;
    ask.shape(
        "confirmations + type",
        "/v2/account/confirmation/list?type=mail_change",
    )?;
    ask.shape("routes", "/v2/tunnel/routes")?;
    ask.shape("number of transfers", "/v2/transfers/count")?;
    ask.shape("RSS feeds", "/v2/rss/list")?;
    ask.shape("a config value", "/v2/config/autoplay_next_video")?;
    ask.get("a missing config value", "/v2/config/putemu-missing")?;
    ask.shape("settings", "/v2/account/settings")?;
    ask.part("config", "/v2/config", |plain| {
        let autoplay = types(&plain["body"]["config"]["autoplay_next_video"]);
        plain["body"]["config"] = json!({ "autoplay_next_video": autoplay });
    })
}
