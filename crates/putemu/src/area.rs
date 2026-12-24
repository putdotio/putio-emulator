pub mod account;
pub mod auth;
pub mod files;
pub mod organize;
pub mod playback;
pub mod trash;

use crate::operation::Operation;

/// Every area that `putemu` can answer.
const AREAS: &[&[Operation]] = &[
    auth::OPERATIONS,
    account::OPERATIONS,
    files::OPERATIONS,
    playback::OPERATIONS,
    organize::OPERATIONS,
    trash::OPERATIONS,
];

pub fn operations() -> impl Iterator<Item = &'static Operation> {
    AREAS.iter().copied().flatten()
}
