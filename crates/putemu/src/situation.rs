use std::collections::BTreeSet;
use std::fs;

use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::area::account::Plan;
use crate::area::files::{Files, Kind};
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
#[serde(default, deny_unknown_fields)]
pub struct Situation {
    pub account: Plan,
    /// These videos show in lists, but their content is gone.
    pub lost_files: BTreeSet<u64>,
    pub faults: Vec<Fault>,
}

impl Situation {
    /// Reads a situation by its name, or from a file.
    pub fn load(name: &str) -> Result<Self, String> {
        known(name)
            .unwrap_or_else(|| Self::read(&fs::read_to_string(name).map_err(|_| unknown(name))?))
    }

    fn read(text: &str) -> Result<Self, String> {
        let situation: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let files = Files::sample();
        let is_video = |id: u64| {
            files
                .get(id)
                .is_some_and(|file| matches!(file.kind, Kind::Video { .. }))
        };
        if let Some(id) = situation.lost_files.iter().find(|id| !is_video(**id)) {
            return Err(format!("file {id} is not a video that can get lost"));
        }
        for fault in &situation.faults {
            fault.check()?;
        }
        let faults = &situation.faults;
        let operations: BTreeSet<_> = faults.iter().map(|fault| &fault.operation).collect();
        if operations.len() < faults.len() {
            return Err("an operation can have only one fault".to_owned());
        }
        Ok(situation)
    }
}

/// A test sends a name or the content of its own file. A name never opens a file.
pub fn from_test<'de, D: Deserializer<'de>>(sent: D) -> Result<Option<Situation>, D::Error> {
    let situation = match Value::deserialize(sent)? {
        Value::Null => return Ok(None),
        Value::String(name) => known(&name).unwrap_or_else(|| Err(unknown(&name))),
        content => Situation::read(&content.to_string()),
    };
    situation.map(Some).map_err(D::Error::custom)
}

fn known(name: &str) -> Option<Result<Situation, String>> {
    let (_, text) = KNOWN.iter().find(|(known, _)| *known == name)?;
    Some(Situation::read(text))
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
            (r#"{"lost_files": [7]}"#, "file 7 is not a video"),
            (r#"{"lost_files": [101]}"#, "file 101 is not a video"),
            (r#"{"lost_files": [1002]}"#, "file 1002 is not a video"),
            (
                r#"{"faults": [{"operation": "x", "effect": "hold"}]}"#,
                "putemu operations",
            ),
            (
                r#"{"faults": [{"operation": "files.list", "effect": "hold"},
                    {"operation": "files.list", "effect": "lose_reply"}]}"#,
                "only one fault",
            ),
        ] {
            let error = Situation::read(text).unwrap_err();
            assert!(error.contains(reason), "{text}: {error}");
        }
        assert!(Situation::load("nothing").unwrap_err().contains("one-503"));
    }
}
