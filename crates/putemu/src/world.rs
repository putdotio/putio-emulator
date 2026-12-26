use std::collections::BTreeSet;
use std::mem;
use std::net::SocketAddr;

use clap::Args;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::area::account::Account;
use crate::area::auth::{Auth, Session};
use crate::area::conversions::Conversions;
use crate::area::files::Files;
use crate::area::history::History;
use crate::area::sharing::Sharing;
use crate::area::transfers::Transfers;
use crate::area::updates::Updates;
use crate::area::uploads::Uploads;
use crate::fault::Faults;
use crate::log::{Log, Records};
use crate::situation::{self, Situation};

/// One private put.io.
#[derive(Debug)]
pub struct World {
    pub setup: Setup,
    pub state: State,
    pub log: Log,
    /// Only a world that a test asked to record has them.
    pub records: Option<Records>,
    pub faults: Faults,
    /// The date that a test chose. Without it, the date of this machine.
    pub clock: Option<Timestamp>,
    /// A closed world has none, so no request can enter it.
    life: Option<watch::Sender<()>>,
}

/// The time from the start of a world to its next reset.
#[derive(Clone, Debug)]
pub struct Life(watch::Receiver<()>);

/// What a test can choose when it makes a world.
#[derive(Clone, Debug, Default, Args, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// Sign in every device without `putemu approve`
    #[arg(long)]
    pub approve_codes: bool,
    /// Keep whole requests for tests, with passwords and other fields
    #[arg(long)]
    pub record: bool,
    /// Start with expired-account, lost-file, multi-audio, one-503 or a JSON file
    #[arg(long, value_name = "NAME", value_parser = Situation::load)]
    #[serde(deserialize_with = "situation::from_test")]
    pub situation: Option<Situation>,
}

/// What a reset gives a world again.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The world that `putemu start` makes is number 1.
    pub number: u64,
    pub address: SocketAddr,
    /// Signed in from the start, so a test can skip the device code.
    pub token: String,
    /// Signs the links to files. Only this one can change before a reset.
    pub download_token: String,
    /// What signed the links that expired.
    pub expired_tokens: Vec<String>,
    pub options: Options,
}

/// What requests change, and what a reset starts again.
#[derive(Debug)]
pub struct State {
    pub auth: Auth,
    pub account: Account,
    pub files: Files,
    pub history: History,
    pub sharing: Sharing,
    pub transfers: Transfers,
    pub conversions: Conversions,
    pub uploads: Uploads,
    pub updates: Updates,
    pub lost_files: BTreeSet<u64>,
    pub multi_audio: bool,
}

impl World {
    pub fn new(setup: Setup) -> Self {
        let situation = setup.options.situation.clone().unwrap_or_default();
        Self {
            records: setup.options.record.then(Records::default),
            setup,
            state: State::sample(&situation),
            log: Log::default(),
            faults: Faults::new(&situation.faults),
            clock: None,
            life: Some(watch::Sender::new(())),
        }
    }

    /// Keeps the address and the first tokens. Everything of the old life ends with its sender.
    pub fn reset(&mut self) {
        let setup = &self.setup;
        *self = Self::new(Setup::new(
            setup.number,
            setup.address,
            setup.options.clone(),
        ));
    }

    /// Refuses every link to a file so far. The account finds the new token in its info.
    pub fn expire_links(&mut self) {
        let first = Setup::name(self.setup.number);
        let number = self.setup.expired_tokens.len() + 2;
        let new = format!("{first}-download-token-{number}");
        let old = mem::replace(&mut self.setup.download_token, new);
        self.setup.expired_tokens.push(old);
    }

    /// Ends everything, and no new life begins.
    pub fn close(&mut self) {
        self.life = None;
    }

    pub fn life(&self) -> Life {
        let ended = || watch::channel(()).1;
        Life(
            self.life
                .as_ref()
                .map_or_else(ended, watch::Sender::subscribe),
        )
    }

    pub fn now(&self) -> Timestamp {
        self.clock.unwrap_or_else(Timestamp::now)
    }

    /// Does everything that the clock made happen since the last request.
    pub fn settle(&mut self) {
        let now = self.now();
        self.state.settle_transfers(now);
        self.state.conversions.settle(now);
    }

    /// Does what the link page does. Returns false for a code it never gave out.
    pub fn approve(&mut self, code: &str) -> bool {
        let now = self.now();
        self.state.auth.approve(&self.setup, now, code)
    }

    pub fn session(&self, token: &str) -> Option<Session> {
        self.state
            .auth
            .session(&self.setup, token)
            .or_else(|| self.state.guest(&self.setup, token, self.now()))
    }
}

impl Life {
    pub fn is_over(&self) -> bool {
        self.0.has_changed().is_err()
    }

    pub async fn over(&mut self) {
        while self.0.changed().await.is_ok() {}
    }
}

impl Setup {
    pub fn new(number: u64, address: SocketAddr, options: Options) -> Self {
        let name = Self::name(number);
        Self {
            number,
            address,
            token: format!("{name}-token"),
            download_token: format!("{name}-download-token"),
            expired_tokens: Vec::new(),
            options,
        }
    }

    /// The first world keeps the token that people type.
    fn name(number: u64) -> String {
        match number {
            1 => "putemu".to_owned(),
            _ => format!("putemu-world-{number}"),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl State {
    fn sample(situation: &Situation) -> Self {
        let files = situation.files().unwrap_or_else(|_| Files::sample());
        Self {
            auth: Auth::default(),
            account: Account {
                plan: situation.account.clone(),
                ..Account::sample()
            },
            history: History::of(&files),
            files,
            sharing: Sharing::sample(),
            transfers: Transfers::default(),
            conversions: Conversions::default(),
            uploads: Uploads::default(),
            updates: Updates::default(),
            lost_files: situation.lost_files.clone(),
            multi_audio: situation.multi_audio,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::api::{ApiError, Call, Reply, answer};
    use crate::operation::{Method, find};

    fn world(name: &str) -> World {
        World::new(Setup {
            token: name.to_owned(),
            download_token: format!("{name}-download"),
            ..Setup::new(
                1,
                ([127, 0, 0, 1], 1).into(),
                Options {
                    approve_codes: true,
                    ..Options::default()
                },
            )
        })
    }

    fn get(world: &mut World, token: &str, path: &str, option: &str) -> Result<Reply, ApiError> {
        let (operation, path) = find(Method::Get, path).unwrap();
        let session = world.session(token);
        let call = Call {
            operation,
            path,
            query: [(option.to_owned(), "1".to_owned())].into(),
            form: [].into(),
            json: Value::Null,
            upload: None,
            session,
            headers: &axum::http::HeaderMap::new(),
            setup: &world.setup,
            base: "http://putemu",
            now: Timestamp::UNIX_EPOCH,
        };
        answer(&mut world.state, &call)
    }

    #[test]
    fn a_world_signs_with_its_own_tokens() {
        let mut one = world("one");
        for (path, option) in [
            ("/v2/account/info", "download_token"),
            ("/v2/files/1001/stream", ""),
            ("/v2/files/1001/subtitles", ""),
            ("/v2/files/1001/hls/media.m3u8", ""),
            ("/hls/playlist/video-1001/index-v1-a1.m3u8", ""),
            ("/hls/playlist/video-1001/iframes-v1-a1.m3u8", ""),
            ("/hls/playlist/subtitle-1002/index.m3u8", ""),
        ] {
            let reply = format!("{:?}", get(&mut one, "one", path, option).unwrap());
            assert!(reply.contains("one-download"), "{path}: {reply}");
            assert!(!reply.contains("putemu-download-token"), "{path}: {reply}");
        }
        for stranger in [
            "two",
            "two-download",
            "putemu-token",
            "putemu-download-token",
        ] {
            assert_eq!(one.session(stranger), None, "{stranger}");
        }
    }
}
