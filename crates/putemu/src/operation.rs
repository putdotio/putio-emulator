use std::collections::BTreeMap;

use serde::Serialize;

use crate::api::{ApiError, Call, Reply};
use crate::area::files::listed_folder;
use crate::area::operations;
use crate::media;
use crate::world::State;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Get, "GET"),
        (Self::Head, "HEAD"),
        (Self::Post, "POST"),
        (Self::Put, "PUT"),
        (Self::Patch, "PATCH"),
        (Self::Delete, "DELETE"),
    ];

    pub fn of_request(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(method, _)| *method)
    }

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(method, _)| *method == self)
            .map_or("", |(_, name)| name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Public,
    Account,
    Media,
    /// Like `Media`, with the error text that subtitles have.
    Subtitle,
    /// A guest with a public link that has not ended.
    Guest,
}

/// Where the reply of an operation comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Evidence {
    /// `cargo xtask compare` checks it against the live API.
    Live,
    Documented,
    Assumed,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionKind {
    Flag,
    /// A flag that only `1` turns on.
    StrictFlag,
    /// A whole number from 0.
    Number,
    /// A whole number that can be below 0.
    Integer,
    Seconds,
    Text,
    OneOf(&'static [&'static str]),
    /// The bytes of an upload.
    File,
}

impl OptionKind {
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Flag | Self::StrictFlag => ON.contains(&value) || OFF.contains(&value),
            Self::Number => value.parse::<u64>().is_ok(),
            Self::Integer => value.parse::<i64>().is_ok(),
            Self::Seconds => value.parse::<f64>().is_ok_and(f64::is_finite),
            Self::Text | Self::File => true,
            Self::OneOf(values) => values.contains(&value),
        }
    }

    pub fn is_on(self, value: &str) -> bool {
        match self {
            Self::Flag => ON.contains(&value),
            Self::StrictFlag => value == "1",
            _ => false,
        }
    }
}

const ON: [&str; 4] = ["1", "true", "True", "yes"];
const OFF: [&str; 3] = ["0", "false", ""];

type Answer = fn(&mut State, &Call<'_>) -> Result<Reply, ApiError>;
pub type Options = &'static [(&'static str, OptionKind)];

#[derive(Debug)]
pub struct Operation {
    pub name: &'static str,
    pub method: Method,
    pub path: &'static str,
    pub access: Access,
    pub query: Options,
    pub form: Options,
    pub evidence: Evidence,
    pub answer: Answer,
}

impl Operation {
    /// An upload goes to its file piece by piece. Other bodies are small.
    pub fn is_upload(&self) -> bool {
        let mut kinds = self.form.iter().map(|(_, kind)| kind);
        kinds.any(|kind| matches!(kind, OptionKind::File))
    }

    /// Whether the address of a request names one file or folder.
    pub fn has_file(&self) -> bool {
        let paths = [
            "/v2/files/{id}",
            "/v2/public_share/files/{id}",
            "/stream/{id}",
            "/download/{id}",
            "/hls/",
        ];
        // A request that revokes a link has the id of the link in the same place.
        let makes_link = self.name == "sharing.links.create";
        makes_link || self.lists_folder() || paths.iter().any(|path| self.path.starts_with(path))
    }

    fn lists_folder(&self) -> bool {
        self.path == "/v2/files/list"
    }

    /// How many segments one stream has.
    pub fn segments(&self) -> usize {
        match self.path {
            "/hls/stream-new/{key}/{segment}" => media::segment_count(),
            "/hls/stream-audio/{key}/{segment}" => media::audio_segment_count(),
            "/hls/stream/{key}/{segment}" => 1,
            _ => 0,
        }
    }
}

/// The file or folder that a request is about, and the segment of its stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub file: Option<u64>,
    pub segment: Option<usize>,
}

impl Target {
    pub fn of(operation: &Operation, path: &PathValues, query: &Values) -> Self {
        if operation.lists_folder() {
            return Self {
                file: listed_folder(query).try_into().ok(),
                segment: None,
            };
        }
        // The keys are `video-1001` and `subtitle-1002`, and a segment is `seg-5-v1-a1.ts`.
        let key = path
            .text
            .first()
            .filter(|_| operation.path.starts_with("/hls/"));
        let file = key.and_then(|key| key.rsplit_once('-')?.1.parse().ok());
        let name = path.text.get(1).and_then(|name| name.strip_prefix("seg-"));
        Self {
            file: path.id.or(file),
            segment: name.and_then(|name| name.split(['-', '.']).next()?.parse().ok()),
        }
    }
}

pub const fn get(
    name: &'static str,
    path: &'static str,
    access: Access,
    query: Options,
    evidence: Evidence,
    answer: Answer,
) -> Operation {
    Operation {
        name,
        method: Method::Get,
        path,
        access,
        query,
        form: &[],
        evidence,
        answer,
    }
}

#[derive(Debug, Default)]
pub struct PathValues {
    pub id: Option<u64>,
    pub text: Vec<String>,
}

/// `HEAD` asks for the same answer as `GET`, unless it has an operation of its own.
pub fn find(method: Method, path: &str) -> Option<(&'static Operation, PathValues)> {
    let found = operations()
        .filter(|operation| operation.method == method)
        .find_map(|operation| Some((operation, match_path(operation.path, path)?)));
    match method {
        Method::Head => found.or_else(|| find(Method::Get, path)),
        _ => found,
    }
}

fn match_path(template: &str, path: &str) -> Option<PathValues> {
    let mut values = PathValues::default();
    let mut actual = path.split('/');
    for expected in template.split('/') {
        let part = actual.next()?;
        if expected == "{id}" {
            values.id = Some(part.parse().ok()?);
        } else if expected.starts_with('{') {
            if part.is_empty() {
                return None;
            }
            values.text.push(part.to_owned());
        } else if expected != part {
            return None;
        }
    }
    actual.next().is_none().then_some(values)
}

pub type Values = BTreeMap<String, String>;

/// Names the options that `putemu` would otherwise ignore without a word.
pub fn unknown_options(operation: &Operation, query: &Values, form: &Values) -> Vec<String> {
    let unknown = |known: Options, values: &Values| {
        values
            .iter()
            .filter(|(name, value)| {
                !known
                    .iter()
                    .any(|(option, kind)| option == name && kind.accepts(value))
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    let mut names = unknown(operation.query, query);
    names.retain(|name| name != "oauth_token");
    names.extend(unknown(operation.form, form));
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn finds_an_operation_by_method_and_path() {
        let (operation, values) = find(Method::Get, "/v2/files/12/subtitles").unwrap();
        assert_eq!((operation.name, values.id), ("files.subtitles", Some(12)));
        assert!(find(Method::Post, "/v2/files/12/subtitles").is_none());
        assert!(find(Method::Get, "/v2/files/abc/subtitles").is_none());
        assert!(find(Method::Get, "/v2/files/12/subtitles/").is_none());
    }

    #[test]
    fn knows_the_methods_that_clients_use() {
        for name in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"] {
            assert_eq!(Method::of_request(name).map(Method::name), Some(name));
        }
        let (operation, _) = find(Method::Head, "/v2/files/list").unwrap();
        assert_eq!(operation.name, "files.list");
        assert_eq!(Method::of_request("TRACE"), None);
    }

    #[test]
    fn every_operation_is_reachable_and_has_its_own_name() {
        for operation in operations() {
            let path = operation.path.replace("{id}", "1").replace(['{', '}'], "");
            let (found, _) = find(operation.method, &path).unwrap();
            assert_eq!(found.name, operation.name);
            let same_name = operations().filter(|other| other.name == operation.name);
            assert_eq!(same_name.count(), 1, "{}", operation.name);
        }
    }

    #[test]
    fn reports_options_and_values_it_would_ignore() {
        let (operation, _) = find(Method::Get, "/v2/files/list").unwrap();
        let query = values(&[
            ("oauth_token", "x"),
            ("breadcrumbs", "1"),
            ("invisible", "1"),
            ("per_page", "many"),
            ("stream_url_parent", "on"),
            ("parent_id", "first"),
        ]);
        assert_eq!(
            unknown_options(operation, &query, &values(&[])),
            ["invisible", "parent_id", "per_page", "stream_url_parent"]
        );
        let form = values(&[("parent_id", "0")]);
        assert_eq!(
            unknown_options(operation, &values(&[]), &form),
            ["parent_id"]
        );
    }

    #[test]
    fn reads_flags_like_the_live_api() {
        for on in ["1", "true", "True", "yes"] {
            assert!(OptionKind::Flag.is_on(on), "{on}");
            assert_eq!(OptionKind::StrictFlag.is_on(on), on == "1", "{on}");
        }
        for off in ["0", "false", ""] {
            assert!(!OptionKind::Flag.is_on(off), "{off}");
            assert!(OptionKind::Flag.accepts(off), "{off}");
        }
        assert!(!OptionKind::Flag.accepts("TRUE"));
    }
}
