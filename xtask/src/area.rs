pub mod account;
pub mod auth;
pub mod files;
pub mod history;
pub mod organize;
pub mod playback;
pub mod sharing;
pub mod trash;

use crate::compare::{Known, Questions};
use crate::guard::Allowed;
use crate::side::Result;

pub const FILMS: &str = "Films";
pub const SHOWS: &str = "Shows";
pub const VIDEO: &str = "Films/Northbound (2019).mp4";
pub const SUBTITLE: &str = "Films/Northbound (2019).en.srt";
pub const EPISODE: &str = "Shows/Low Tide/Low Tide – Episode 1.mp4";

/// What the comparison asks about one area.
pub struct Area {
    /// The only requests it may send. `{}` stands for any name.
    pub allowed: &'static [Allowed],
    pub known: &'static [Known],
    pub ask: fn(&mut Questions<'_>) -> Result<()>,
}

macro_rules! area {
    ($name:ident) => {
        Area {
            allowed: $name::ALLOWED,
            known: $name::KNOWN,
            ask: $name::ask,
        }
    };
}

pub const AREAS: &[Area] = &[
    area!(auth),
    area!(account),
    area!(files),
    area!(playback),
    area!(organize),
    area!(trash),
    area!(history),
    area!(sharing),
];
