use std::collections::VecDeque;

use serde::Serialize;

const LIMIT: usize = 10_000;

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
}

impl Entry {
    pub fn is_unknown(&self) -> bool {
        self.operation.is_none() || !self.unknown_options.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct Log {
    entries: VecDeque<Entry>,
    count: u64,
}

impl Log {
    pub fn add(&mut self, mut entry: Entry) -> Entry {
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
            });
        }
        assert_eq!(log.dropped(), 3);
        assert_eq!(log.entries().next().map(|entry| entry.number), Some(4));
    }
}
