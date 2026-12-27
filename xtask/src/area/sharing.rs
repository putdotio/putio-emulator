use crate::compare::{Known, Questions};
use crate::guard::{Allowed, Effect};
use crate::side::Result;

pub const ALLOWED: &[Allowed] = &[
    ("GET", "/v2/friends/list", Effect::Reads),
    ("GET", "/v2/friends/waiting-requests", Effect::Reads),
    ("GET", "/v2/friends/waiting-requests-count", Effect::Reads),
    ("GET", "/v2/files/shared", Effect::Reads),
    ("GET", "/v2/files/{}/shared-with-v2", Effect::Reads),
    ("GET", "/v2/public_share/list", Effect::Reads),
];

pub const KNOWN: &[Known] = &[(
    "shared files",
    &["body shared"],
    "the test account shares files, the sample account does not",
)];

pub fn ask(ask: &mut Questions<'_>) -> Result<()> {
    for (name, path) in [
        ("friends", "/v2/friends/list"),
        ("friend requests", "/v2/friends/waiting-requests"),
        (
            "number of friend requests",
            "/v2/friends/waiting-requests-count",
        ),
        ("shared files", "/v2/files/shared"),
        ("public links", "/v2/public_share/list"),
    ] {
        ask.shape(name, path)?;
    }
    Ok(())
}
