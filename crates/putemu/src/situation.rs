use std::collections::BTreeSet;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::area::account::Plan;
use crate::area::files::Files;
use crate::fault::Fault;

const KNOWN: [(&str, &str); 3] = [
    (
        "expired-account",
        include_str!("../situations/expired-account.json"),
    ),
    ("lost-file", include_str!("../situations/lost-file.json")),
    ("one-503", include_str!("../situations/one-503.json")),
];

/// What is wrong in a world from its start, and again after each reset.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(try_from = "Source")]
pub struct Situation {
    pub account: Plan,
    /// These files show in lists, but their content is gone.
    pub lost_files: BTreeSet<u64>,
    pub faults: Vec<Fault>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Content {
    account: Plan,
    lost_files: BTreeSet<u64>,
    faults: Vec<Fault>,
}

/// A test sends a name or the content of its own file.
#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Name(String),
    Content(serde_json::Value),
}

impl Situation {
    /// Reads a situation by its name, or from a file.
    pub fn load(name: &str) -> Result<Self, String> {
        if let Some((_, text)) = KNOWN.iter().find(|(known, _)| *known == name) {
            return Self::read(text);
        }
        let text = fs::read_to_string(name).map_err(|_| unknown(name))?;
        Self::read(&text)
    }

    fn read(text: &str) -> Result<Self, String> {
        let content: Content = serde_json::from_str(text).map_err(|error| error.to_string())?;
        content.check()
    }
}

impl TryFrom<Source> for Situation {
    type Error = String;

    /// Never opens a file, because the request names it.
    fn try_from(source: Source) -> Result<Self, String> {
        match source {
            Source::Name(name) => match KNOWN.iter().find(|(known, _)| *known == name) {
                Some((_, text)) => Self::read(text),
                None => Err(unknown(&name)),
            },
            Source::Content(content) => Self::read(&content.to_string()),
        }
    }
}

impl Content {
    fn check(self) -> Result<Situation, String> {
        let files = Files::sample();
        if let Some(id) = self.lost_files.iter().find(|id| files.get(**id).is_none()) {
            return Err(format!("there is no file {id} to lose"));
        }
        for fault in &self.faults {
            fault.check()?;
        }
        Ok(Situation {
            account: self.account,
            lost_files: self.lost_files,
            faults: self.faults,
        })
    }
}

fn unknown(name: &str) -> String {
    let known = KNOWN.map(|(name, _)| name).join(", ");
    format!("{name} is not a file or a situation: {known}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_situation_changes_something() {
        let nothing = serde_json::json!(Situation::default());
        for (name, _) in KNOWN {
            let situation = Situation::load(name).unwrap();
            assert_ne!(serde_json::json!(situation), nothing, "{name}");
        }
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        for (text, reason) in [
            (r#"{"acount": {}}"#, "unknown field"),
            (r#"{"account": {"stattus": "active"}}"#, "unknown field"),
            (r#"{"account": {"status": "gone"}}"#, "unknown variant"),
            (r#"{"lost_files": [7]}"#, "no file 7"),
            (
                r#"{"faults": [{"operation": "x", "effect": "hold"}]}"#,
                "putemu operations",
            ),
        ] {
            let error = Situation::read(text).unwrap_err();
            assert!(error.contains(reason), "{text}: {error}");
        }
        assert!(Situation::load("nothing").unwrap_err().contains("one-503"));
    }
}
