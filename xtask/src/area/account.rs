use serde_json::json;

use crate::compare::{Known, Questions, types};
use crate::side::{Result, Token};

pub const ALLOWED: &[(&str, &str)] = &[
    ("GET", "/v2/account/info"),
    ("GET", "/v2/account/settings"),
    ("GET", "/v2/config"),
];

pub const KNOWN: &[Known] = &[];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    let side = ask.side;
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
    ask.shape(
        "account + download_token",
        "/v2/account/info?download_token=1",
    )?;
    ask.shape("account + features", "/v2/account/info?features=1")?;
    ask.shape("settings", "/v2/account/settings")?;
    let mut config = side.plain(&side.get("/v2/config")?);
    let autoplay = types(&config["body"]["config"]["autoplay_next_video"]);
    config["body"]["config"] = json!({ "autoplay_next_video": autoplay });
    ask.answers.push(("config".to_owned(), config));
    Ok(())
}
