use crate::compare::{Known, Questions};
use crate::side::{Result, Token};

pub const ALLOWED: &[(&str, &str)] = &[("GET", "/v2/oauth2/validate")];

pub const KNOWN: &[Known] = &[];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    ask.shape("validate", "/v2/oauth2/validate")?;
    for (name, token) in [("a wrong", Token::Is("nope")), ("no", Token::None)] {
        ask.send(
            &format!("validate with {name} token"),
            "GET",
            "/v2/oauth2/validate",
            token,
            &[],
        )?;
    }
    Ok(())
}
