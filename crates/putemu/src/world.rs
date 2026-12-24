use crate::area::account::Account;
use crate::area::auth::Auth;
use crate::area::files::Files;

/// One private put.io: an account, its files and who is signed in.
#[derive(Debug)]
pub struct World {
    pub auth: Auth,
    pub account: Account,
    pub files: Files,
}

impl World {
    pub fn new(approve_codes: bool) -> Self {
        Self {
            auth: Auth::new(approve_codes),
            account: Account::sample(),
            files: Files::sample(),
        }
    }
}
