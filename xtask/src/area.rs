pub mod account;
pub mod auth;
pub mod files;
pub mod history;
pub mod organize;
pub mod playback;
pub mod sharing;
pub mod transfers;
pub mod trash;
pub mod uploads;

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

/// Options of answers that are `Live`, but that no question sends: the
/// operation, the option and the reason.
pub const NOT_SENT: &[(&str, &str, &str)] = &[
    ("files.move", "cursor", CURSOR),
    ("files.move", "exclude_ids", WITH_CURSOR),
    ("files.delete", "cursor", CURSOR),
    ("files.delete", "exclude_ids", WITH_CURSOR),
    ("files.watch-status", "cursor", CURSOR),
    ("files.watch-status", "exclude_ids", WITH_CURSOR),
    ("trash.restore", "cursor", CURSOR),
    ("trash.restore", "exclude_ids", WITH_CURSOR),
    ("trash.delete", "cursor", CURSOR),
    ("trash.delete", "exclude_ids", WITH_CURSOR),
    ("files.next", "file_type=FOLDER", NEXT),
    ("files.next", "file_type=FILE", NEXT),
    ("files.next", "file_type=AUDIO", NEXT),
    ("files.next", "file_type=IMAGE", NEXT),
    ("files.next", "file_type=ARCHIVE", NEXT),
    ("files.next", "file_type=PDF", NEXT),
    ("files.next", "file_type=TEXT", NEXT),
    ("files.next", "file_type=SWF", NEXT),
];
/// Answers of operations that are `Live`, but that were never compared: the
/// operation, what the client sends and the reason.
pub const NOT_COMPARED: &[(&str, &str, &str)] = &[
    ("files.upload", "a .torrent file", TORRENT),
    ("uploads.append", "a .torrent file", TORRENT),
];
const TORRENT: &str = "it could start a download in the account";
const CURSOR: &str =
    "a cursor selects files that the comparison cannot check before it changes them";
const WITH_CURSOR: &str = "it works only together with a cursor";
const NEXT: &str =
    "put.io can suggest a file from another folder, and putemu treats every type alike";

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
    area!(uploads),
    area!(transfers),
    area!(trash),
    area!(history),
    area!(sharing),
];
