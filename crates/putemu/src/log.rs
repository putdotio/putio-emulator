use std::collections::VecDeque;

use serde::Serialize;

const LIMIT: usize = 10_000;
const TEXT_BYTES: usize = 200;
const OPTIONS: usize = 20;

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

/// What one request did. It has no token, header, body or option value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub number: u64,
    pub method: String,
    /// The shape of the path for a known operation, or the path itself.
    pub path: String,
    pub operation: Option<&'static str>,
    pub file: Option<u64>,
    pub status: u16,
    pub unknown_options: Vec<String>,
    /// `putemu` could not answer the request or ignored a part of it.
    pub unknown: bool,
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
    fn keeps_the_newest_requests_and_counts_the_rest() {
        let mut log = Log::default();
        for _ in 0..LIMIT + 3 {
            log.add(Entry {
                number: 0,
                method: "GET".to_owned(),
                path: "/".to_owned(),
                operation: None,
                file: None,
                status: 501,
                unknown_options: Vec::new(),
                unknown: true,
            });
        }
        assert_eq!(log.dropped(), 3);
        assert_eq!(log.entries().next().map(|entry| entry.number), Some(4));
    }
}
