pub mod account;
pub mod auth;
pub mod conversions;
pub mod files;
pub mod history;
pub mod organize;
pub mod playback;
pub mod sharing;
pub mod transfers;
pub mod trash;
pub mod updates;
pub mod uploads;

use crate::operation::Operation;

/// Every area that `putemu` can answer.
const AREAS: &[&[Operation]] = &[
    auth::OPERATIONS,
    account::OPERATIONS,
    files::OPERATIONS,
    playback::OPERATIONS,
    organize::OPERATIONS,
    uploads::OPERATIONS,
    transfers::OPERATIONS,
    conversions::OPERATIONS,
    updates::OPERATIONS,
    trash::OPERATIONS,
    history::OPERATIONS,
    sharing::OPERATIONS,
];

pub fn operations() -> impl Iterator<Item = &'static Operation> {
    AREAS.iter().copied().flatten()
}
