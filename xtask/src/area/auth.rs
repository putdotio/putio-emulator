use crate::compare::{Known, Questions};
use crate::guard::{Allowed, Effect};
use crate::side::{Result, Token};

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/oauth2/validate", Effect::Reads),
    ("GET", "/v2/oauth/grants/", Effect::Reads),
    ("GET", "/v2/oauth/grants", Effect::Reads),
    ("GET", "/v2/oauth/clients/", Effect::Reads),
    ("GET", "/v2/oauth/clients", Effect::Reads),
    ("GET", "/v2/oauth/apps/popular", Effect::Reads),
];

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
    for path in ["grants/", "grants", "clients/", "clients", "apps/popular"] {
        ask.shape(&format!("oauth {path}"), &format!("/v2/oauth/{path}"))?;
    }
    Ok(())
}
