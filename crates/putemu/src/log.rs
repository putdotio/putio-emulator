use std::collections::VecDeque;

use serde::Serialize;
use serde_json::{Value, json};

use crate::fault::{Mark, write_mark};
use crate::operation::Values;

const LIMIT: usize = 10_000;
const TEXT_BYTES: usize = 200;
const OPTIONS: usize = 20;
const RECORDS: usize = 1000;
const RECORDED_BYTES: usize = 8 * 1024 * 1024;
const TOKENS: [&str; 2] = ["oauth_token", "access_token"];
const UNKNOWN: &str = "unknown";

/// Text of a request that is safe to keep and to print. Control characters show as text.
fn shown(text: &str) -> String {
    let mut shown = String::new();
    for letter in text.chars() {
        let letter = match letter {
            '"' | '\'' => letter.to_string(),
            _ => letter.escape_debug().to_string(),
        };
        if shown.len() + letter.len() > TEXT_BYTES {
            shown.push('…');
            break;
        }
        shown.push_str(&letter);
    }
    shown
}

/// What one request did. It has no token, header or body, and no option value except the
/// number of a folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub number: u64,
    pub method: String,
    /// The shape of the path for a known operation, or the path itself.
    pub path: String,
    pub operation: Option<&'static str>,
    /// What the address names: a file, a folder or something else with an ID.
    pub file: Option<u64>,
    pub segment: Option<usize>,
    /// Nothing when no reply went out: the client left, or a fault ended the upload.
    pub status: Option<u16>,
    pub unknown_options: Vec<String>,
    /// `putemu` could not answer the request or ignored a part of it.
    pub unknown: bool,
    /// What a fault did so far. `status` is the reply that the request had without a cut or
    /// a loss.
    #[serde(serialize_with = "write_mark")]
    pub fault: Mark,
}

#[derive(Debug, Default)]
pub struct Log {
    entries: VecDeque<Entry>,
    count: u64,
}

impl Log {
    pub fn add(&mut self, mut entry: Entry) -> Entry {
        entry.method = shown(&entry.method);
        entry.path = shown(&entry.path);
        let more = entry.unknown_options.len().saturating_sub(OPTIONS);
        entry.unknown_options.truncate(OPTIONS);
        for name in &mut entry.unknown_options {
            *name = shown(name);
        }
        if more > 0 {
            entry.unknown_options.push(format!("and {more} more"));
        }
        self.count += 1;
        entry.number = self.count;
        if self.entries.len() == LIMIT {
            self.entries.pop_front();
        }
        self.entries.push_back(entry.clone());
        entry
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn dropped(&self) -> u64 {
        self.count - self.entries.len() as u64
    }
}

/// A whole request, as a test wants to see it.
#[derive(Debug, Serialize)]
pub struct Record {
    pub method: String,
    pub path: String,
    pub query: Values,
    /// The fields of a form or of a JSON object, as text.
    pub form: Values,
    pub json: Value,
    /// Why the body is not here.
    pub body_missing: Option<String>,
    pub authorization: Option<String>,
}

impl Record {
    /// A token of another put.io could be real, so nobody gets to see it.
    pub fn hide_tokens(&mut self, is_known: impl Fn(&str) -> bool) {
        for values in [&mut self.query, &mut self.form] {
            for (name, value) in values {
                if TOKENS.contains(&name.as_str())
                    || (self.path == "/v2/public_share" && name == "id")
                {
                    if !is_known(value) {
                        UNKNOWN.clone_into(value);
                    }
                } else {
                    hide_in_text(value, &is_known);
                }
            }
        }
        hide_in(&mut self.json, &is_known);
        if let Some(header) = &mut self.authorization {
            let (scheme, token) = header.split_once(' ').unwrap_or(("", header));
            if !is_known(token) {
                *header = match scheme.to_lowercase().as_str() {
                    "bearer" | "token" | "basic" => format!("{scheme} {UNKNOWN}"),
                    _ => UNKNOWN.to_owned(),
                };
            }
        }
    }
}

/// Text can hold JSON. It stays exactly as sent when it cannot name a token.
fn hide_in_text(text: &mut String, is_known: &impl Fn(&str) -> bool) {
    let names_token = TOKENS.iter().any(|name| text.contains(name));
    if !names_token && !text.contains("\\u") {
        return;
    }
    match serde_json::from_str(text) {
        Ok(mut sent @ (Value::Array(_) | Value::Object(_))) => {
            hide_in(&mut sent, is_known);
            *text = sent.to_string();
        }
        _ if names_token => UNKNOWN.clone_into(text),
        _ => {}
    }
}

fn hide_in(json: &mut Value, is_known: &impl Fn(&str) -> bool) {
    match json {
        Value::String(text) => hide_in_text(text, is_known),
        Value::Array(items) => items.iter_mut().for_each(|item| hide_in(item, is_known)),
        Value::Object(fields) => {
            for (name, value) in fields {
                if !TOKENS.contains(&name.as_str()) {
                    hide_in(value, is_known);
                } else if !value.as_str().is_some_and(is_known) {
                    *value = json!(UNKNOWN);
                }
            }
        }
        _ => {}
    }
}

/// The newest whole requests, up to a size.
#[derive(Debug, Default)]
pub struct Records {
    entries: VecDeque<Record>,
    sizes: VecDeque<usize>,
    dropped: u64,
}

impl Records {
    pub fn add(&mut self, record: Record) {
        self.sizes.push_back(json!(record).to_string().len());
        self.entries.push_back(record);
        while self.entries.len() > RECORDS || self.sizes.iter().sum::<usize>() > RECORDED_BYTES {
            self.entries.pop_front();
            self.sizes.pop_front();
            self.dropped += 1;
        }
    }

    pub fn entries(&self) -> &VecDeque<Record> {
        &self.entries
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_control_characters_as_text() {
        for (text, expected) in [
            ("it's \"ok\" é", "it's \"ok\" é"),
            ("a\n200 GET", "a\\n200 GET"),
            ("\u{1b}[2J\r", "\\u{1b}[2J\\r"),
            ("\u{9b}2J\u{202e}", "\\u{9b}2J\\u{202e}"),
            ("\\n", "\\\\n"),
        ] {
            assert_eq!(shown(text), expected);
        }
        let long = "é".repeat(100);
        assert_eq!(shown(&long), long);
        assert_eq!(shown(&format!("{long}é")), format!("{long}…"));
        assert_eq!(shown(&"\u{1}".repeat(200)), "\\u{1}".repeat(40) + "…");
    }

    #[test]
    fn hides_tokens_in_text() {
        for (text, expected) in [
            (r#"{ "a": 1.0 }"#, r#"{ "a": 1.0 }"#),
            (r"C:\users", r"C:\users"),
            (
                r#"{ "oauth_token": "known" }"#,
                r#"{"oauth_token":"known"}"#,
            ),
            (
                r#"{"oauth_token":"real","oauth_token":"known"}"#,
                r#"{"oauth_token":"known"}"#,
            ),
            (r#"{"a":{"oauth_token":"real"},"a":1}"#, r#"{"a":1}"#),
            (
                r#"{"\u006fauth_token":"real"}"#,
                r#"{"oauth_token":"unknown"}"#,
            ),
            ("https://example.com/?oauth_token=real", "unknown"),
        ] {
            let mut shown = text.to_owned();
            hide_in_text(&mut shown, &|token: &str| token == "known");
            assert_eq!(shown, expected, "{text}");
        }
    }

    #[test]
    fn keeps_the_newest_requests_and_counts_the_rest() {
        let mut log = Log::default();
        for _ in 0..LIMIT + 3 {
            log.add(Entry {
                number: 0,
                method: "GET".to_owned(),
                path: "/".to_owned(),
                operation: None,
                file: None,
                segment: None,
                status: Some(501),
                unknown_options: Vec::new(),
                unknown: true,
                fault: Mark::default(),
            });
        }
        assert_eq!(log.dropped(), 3);
        assert_eq!(log.entries().next().map(|entry| entry.number), Some(4));
    }
}
