use serde_json::json;

use crate::compare::{FLAG_VALUES, Known, Questions, types};
use crate::guard::{Allowed, Effect};
use crate::side::{Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/account/info", Effect::Reads),
    ("GET", "/v2/account/settings", Effect::Reads),
    ("GET", "/v2/config", Effect::Reads),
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
    for option in ["download_token", "features", "pas"] {
        for value in FLAG_VALUES {
            let query = format!("{option}={value}");
            let path = format!("/v2/account/info?{query}");
            ask.shape(&format!("account + {query}"), &path)?;
        }
    }
    ask.shape("settings", "/v2/account/settings")?;
    ask.part("config", "/v2/config", |plain| {
        let autoplay = types(&plain["body"]["config"]["autoplay_next_video"]);
        plain["body"]["config"] = json!({ "autoplay_next_video": autoplay });
    })
}
