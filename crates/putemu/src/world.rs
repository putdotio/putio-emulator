use std::collections::BTreeMap;

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use crate::media;

pub const ROOT: u64 = 0;
/// Signed in from the start, so a test can skip the device code.
pub const READY_TOKEN: &str = "putemu-token";
pub const DOWNLOAD_TOKEN: &str = "putemu-download-token";
pub const USER_ID: u64 = 1;

/// One private put.io: an account, its files and who is signed in.
#[derive(Debug)]
pub struct World {
    pub account: Account,
    files: BTreeMap<u64, File>,
    tokens: Vec<String>,
    codes: BTreeMap<String, Code>,
    approve_codes: bool,
}

#[derive(Debug)]
pub struct Account {
    pub username: String,
    pub mail: String,
    pub disk_size: u64,
    pub settings: Map<String, Value>,
    pub config: Map<String, Value>,
}

#[derive(Clone, Debug)]
pub struct File {
    pub id: u64,
    pub parent: Option<u64>,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    pub first_accessed_at: Option<String>,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Video { start_from: u64 },
    Text { text: &'static str },
}

#[derive(Debug, PartialEq, Eq)]
enum Code {
    Waiting,
    Approved { token: String },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Session {
    Account { token_id: u64 },
    Download,
}

impl File {
    pub fn file_type(&self) -> &'static str {
        match self.kind {
            Kind::Folder => "FOLDER",
            Kind::Video { .. } => "VIDEO",
            Kind::Text { .. } => "TEXT",
        }
    }

    pub fn bytes(&self) -> &'static [u8] {
        match self.kind {
            Kind::Folder => &[],
            Kind::Video { .. } => media::VIDEO,
            Kind::Text { text } => text.as_bytes(),
        }
    }

    pub fn stem(&self) -> &str {
        self.name
            .rsplit_once('.')
            .map_or(self.name.as_str(), |(stem, _)| stem)
    }

    pub fn extension(&self) -> Option<&str> {
        match self.kind {
            Kind::Folder => None,
            _ => self.name.rsplit_once('.').map(|(_, extension)| extension),
        }
    }
}

impl World {
    pub fn new(approve_codes: bool) -> Self {
        let video = Kind::Video { start_from: 0 };
        let text = Kind::Text {
            text: media::SUBTITLE,
        };
        let files = [
            (ROOT, None, "Your Files", Kind::Folder),
            (101, Some(ROOT), "Films", Kind::Folder),
            (102, Some(ROOT), "Shows", Kind::Folder),
            (103, Some(102), "Low Tide", Kind::Folder),
            (1001, Some(101), "Northbound (2019).mp4", video.clone()),
            (1002, Some(101), "Northbound (2019).en.srt", text),
            (1003, Some(103), "Low Tide – Episode 1.mp4", video.clone()),
            (1004, Some(103), "Low Tide – Episode 2.mp4", video),
        ]
        .into_iter()
        .map(|(id, parent, name, kind)| {
            let file = File {
                id,
                parent,
                name: name.to_owned(),
                created_at: "2026-01-05T12:00:00".to_owned(),
                updated_at: "2026-01-05T12:00:00".to_owned(),
                first_accessed_at: None,
                kind,
            };
            (id, file)
        })
        .collect();
        Self {
            account: Account::sample(),
            files,
            tokens: vec![READY_TOKEN.to_owned()],
            codes: BTreeMap::new(),
            approve_codes,
        }
    }

    pub fn create_code(&mut self) -> String {
        let code = code_text(self.codes.len() as u64);
        self.codes.insert(code.clone(), Code::Waiting);
        if self.approve_codes {
            self.approve(&code);
        }
        code
    }

    /// Does what the link page does. Returns false for a code it never gave out.
    pub fn approve(&mut self, code: &str) -> bool {
        let Some(state) = self.codes.get_mut(code) else {
            return false;
        };
        if *state == Code::Waiting {
            let token = format!("{READY_TOKEN}-{}", self.tokens.len() + 1);
            self.tokens.push(token.clone());
            *state = Code::Approved { token };
        }
        true
    }

    /// `None` for an unknown code, `Some(None)` while nobody approved it.
    pub fn code_token(&self, code: &str) -> Option<Option<&str>> {
        self.codes.get(code).map(|state| match state {
            Code::Waiting => None,
            Code::Approved { token } => Some(token.as_str()),
        })
    }

    pub fn session(&self, token: &str) -> Option<Session> {
        if token == DOWNLOAD_TOKEN {
            return Some(Session::Download);
        }
        let index = self.tokens.iter().position(|known| known == token)?;
        Some(Session::Account {
            token_id: index as u64 + 1,
        })
    }

    pub fn file(&self, id: u64) -> Option<&File> {
        self.files.get(&id)
    }

    pub fn children(&self, folder: u64) -> Vec<&File> {
        let mut files: Vec<_> = self
            .files
            .values()
            .filter(|file| file.parent == Some(folder))
            .collect();
        files.sort_by_key(|file| file.name.to_lowercase());
        files
    }

    pub fn size(&self, file: &File) -> u64 {
        match file.kind {
            Kind::Folder => self
                .children(file.id)
                .into_iter()
                .map(|child| self.size(child))
                .sum(),
            _ => file.bytes().len() as u64,
        }
    }

    /// The folders above a file, from the root down.
    pub fn ancestors(&self, file: &File) -> Vec<&File> {
        let mut folders = Vec::new();
        let mut next = file.parent;
        while let Some(folder) = next.and_then(|id| self.files.get(&id)) {
            folders.push(folder);
            next = folder.parent;
        }
        folders.reverse();
        folders
    }

    /// Subtitle files that sit next to a file and start with its name.
    pub fn subtitles(&self, file: &File) -> Vec<&File> {
        let Some(folder) = file.parent else {
            return Vec::new();
        };
        self.children(folder)
            .into_iter()
            .filter(|other| other.extension() == Some("srt") && other.name.starts_with(file.stem()))
            .collect()
    }

    pub fn next_file(&self, file: &File, file_type: &str) -> Option<&File> {
        self.children(file.parent?)
            .into_iter()
            .skip_while(|other| other.id != file.id)
            .skip(1)
            .find(|other| other.file_type() == file_type)
    }

    pub fn set_start_from(&mut self, id: u64, seconds: u64) {
        if let Some(File {
            kind: Kind::Video { start_from },
            ..
        }) = self.files.get_mut(&id)
        {
            *start_from = seconds;
        }
    }

    pub fn mark_accessed(&mut self, id: u64, now: Timestamp) {
        if let Some(file) = self.files.get_mut(&id) {
            file.first_accessed_at
                .get_or_insert_with(|| now.strftime("%Y-%m-%dT%H:%M:%S").to_string());
        }
    }
}

impl Account {
    fn sample() -> Self {
        let object = |value: Value| match value {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        Self {
            username: "robin".to_owned(),
            mail: "robin@example.com".to_owned(),
            disk_size: 100_000_000_000,
            settings: object(json!({
                "beta_user": false,
                "callback_url": "",
                "dark_theme": false,
                "default_download_folder": 0,
                "diagnostics_enabled": false,
                "dont_autoselect_subtitles": false,
                "fluid_layout": false,
                "hide_subtitles": false,
                "history_enabled": true,
                "is_invisible": false,
                "locale": null,
                "login_mails_enabled": true,
                "next_episode": true,
                "played_threshold_percent": 95,
                "product_analytics_enabled": false,
                "pushover_token": "",
                "show_optimistic_usage": false,
                "sort_by": "NAME_ASC",
                "start_from": true,
                "subtitle_languages": ["eng", null],
                "theater_mode": false,
                "theme": "auto",
                "transfer_sort_by": null,
                "trash_enabled": true,
                "tunnel_route_name": "default",
                "two_factor_enabled": false,
                "use_private_download_ip": false,
                "use_start_from": true,
                "video_player": null,
            })),
            config: object(json!({ "autoplay_next_video": true })),
        }
    }
}

/// Six letters that differ for every code and stay the same on every run.
fn code_text(number: u64) -> String {
    const LETTERS: u64 = 26;
    const CODES: u64 = LETTERS.pow(6);
    let mut value = (number * 7_368_787 + 123_456_789) % CODES;
    let mut text = String::new();
    for _ in 0..6 {
        text.push(char::from(b'A' + (value % LETTERS) as u8));
        value /= LETTERS;
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn codes_do_not_repeat() {
        let codes: BTreeSet<_> = (0..10_000).map(code_text).collect();
        assert_eq!(codes.len(), 10_000);
    }

    #[test]
    fn a_code_gives_one_token_after_approval() {
        let mut world = World::new(false);
        let code = world.create_code();
        assert_eq!(world.code_token(&code), Some(None));
        assert!(world.approve(&code));
        let token = world
            .code_token(&code)
            .flatten()
            .map(str::to_owned)
            .unwrap();
        assert!(world.approve(&code));
        assert_eq!(world.code_token(&code).flatten(), Some(token.as_str()));
        assert_eq!(
            world.session(&token),
            Some(Session::Account { token_id: 2 })
        );
        assert!(!world.approve("NOPE"));
        assert_eq!(world.code_token("NOPE"), None);
    }
}
