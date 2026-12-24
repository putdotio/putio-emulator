use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Public,
    Account,
    Media,
    /// Like `Media`, with the error text that subtitles have.
    Subtitle,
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

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Flag,
    Number,
    Text,
    OneOf(&'static [&'static str]),
}

impl Kind {
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Flag => matches!(value, "0" | "1"),
            Self::Number => value.parse::<f64>().is_ok_and(f64::is_finite),
            Self::Text => true,
            Self::OneOf(values) => values.contains(&value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    CodeCreate,
    CodeCheck,
    TokenValidate,
    AccountInfo,
    AccountSettings,
    Config,
    FilesList,
    FilesListContinue,
    Subtitles,
    SubtitleDownload,
    NextFile,
    StartFromGet,
    StartFromSet,
    StartFromDelete,
    Mp4Status,
    Mp4Stream,
    Stream,
    HlsMaster,
    HlsVideo,
    HlsKeyframes,
    HlsSubtitles,
    HlsSegment,
    HlsSubtitleSegment,
    Content,
    Screenshot,
    Thumbnail,
    FileIcon,
    Avatar,
}

type Options = &'static [(&'static str, Kind)];

#[derive(Debug)]
pub struct Operation {
    pub op: Op,
    pub name: &'static str,
    pub method: Method,
    pub path: &'static str,
    pub access: Access,
    pub query: Options,
    pub form: Options,
    pub evidence: Evidence,
}

const FILE_TYPES: Kind = Kind::OneOf(&[
    "FOLDER", "FILE", "AUDIO", "VIDEO", "IMAGE", "ARCHIVE", "PDF", "TEXT", "SWF",
]);

const fn get(
    op: Op,
    name: &'static str,
    path: &'static str,
    access: Access,
    query: Options,
    evidence: Evidence,
) -> Operation {
    Operation {
        op,
        name,
        method: Method::Get,
        path,
        access,
        query,
        form: &[],
        evidence,
    }
}

pub static OPERATIONS: &[Operation] = &[
    get(
        Op::CodeCreate,
        "auth.code.create",
        "/v2/oauth2/oob/code",
        Access::Public,
        &[("app_id", Kind::Number), ("client_name", Kind::Text)],
        Evidence::Documented,
    ),
    get(
        Op::CodeCheck,
        "auth.code.check",
        "/v2/oauth2/oob/code/{code}",
        Access::Public,
        &[],
        Evidence::Documented,
    ),
    get(
        Op::TokenValidate,
        "auth.token.validate",
        "/v2/oauth2/validate",
        Access::Public,
        &[],
        Evidence::Live,
    ),
    get(
        Op::AccountInfo,
        "account.info",
        "/v2/account/info",
        Access::Account,
        &[("download_token", Kind::Flag), ("features", Kind::Flag)],
        Evidence::Live,
    ),
    get(
        Op::AccountSettings,
        "account.settings",
        "/v2/account/settings",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    get(
        Op::Config,
        "config",
        "/v2/config",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    get(
        Op::FilesList,
        "files.list",
        "/v2/files/list",
        Access::Account,
        &[
            ("parent_id", Kind::Number),
            ("per_page", Kind::Number),
            ("breadcrumbs", Kind::Flag),
            ("media_info_parent", Kind::Flag),
            ("mp4_status_parent", Kind::Flag),
            ("mp4_stream_url_parent", Kind::Flag),
            ("stream_url_parent", Kind::Flag),
            ("video_metadata_parent", Kind::Flag),
        ],
        Evidence::Live,
    ),
    Operation {
        op: Op::FilesListContinue,
        name: "files.list.continue",
        method: Method::Post,
        path: "/v2/files/list/continue",
        access: Access::Account,
        query: &[("per_page", Kind::Number)],
        form: &[("cursor", Kind::Text), ("per_page", Kind::Number)],
        evidence: Evidence::Live,
    },
    get(
        Op::Subtitles,
        "files.subtitles",
        "/v2/files/{id}/subtitles",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    get(
        Op::SubtitleDownload,
        "files.subtitles.download",
        "/v2/files/{id}/subtitles/{key}",
        Access::Subtitle,
        &[("format", Kind::OneOf(&["webvtt"]))],
        Evidence::Live,
    ),
    get(
        Op::NextFile,
        "files.next",
        "/v2/files/{id}/next-file",
        Access::Account,
        &[("file_type", FILE_TYPES)],
        Evidence::Live,
    ),
    get(
        Op::StartFromGet,
        "files.start-from",
        "/v2/files/{id}/start-from",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    Operation {
        op: Op::StartFromSet,
        name: "files.start-from.set",
        method: Method::Post,
        path: "/v2/files/{id}/start-from/set",
        access: Access::Account,
        query: &[],
        form: &[("time", Kind::Number)],
        evidence: Evidence::Live,
    },
    get(
        Op::StartFromDelete,
        "files.start-from.delete",
        "/v2/files/{id}/start-from/delete",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    get(
        Op::Mp4Status,
        "files.mp4",
        "/v2/files/{id}/mp4",
        Access::Account,
        &[],
        Evidence::Live,
    ),
    get(
        Op::Mp4Stream,
        "files.mp4.stream",
        "/v2/files/{id}/mp4/stream",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::Stream,
        "files.stream",
        "/v2/files/{id}/stream",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::HlsMaster,
        "files.hls",
        "/v2/files/{id}/hls/media.m3u8",
        Access::Media,
        &[("max_subtitle_count", Kind::Number)],
        Evidence::Live,
    ),
    get(
        Op::HlsVideo,
        "media.hls.video",
        "/hls/playlist/{key}/index-v1-a1.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::HlsKeyframes,
        "media.hls.keyframes",
        "/hls/playlist/{key}/iframes-v1-a1.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::HlsSubtitles,
        "media.hls.subtitles",
        "/hls/playlist/{key}/index.m3u8",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::HlsSegment,
        "media.hls.segment",
        "/hls/stream-new/{key}/{segment}",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::HlsSubtitleSegment,
        "media.hls.subtitle-segment",
        "/hls/stream/{key}/{segment}",
        Access::Media,
        &[],
        Evidence::Live,
    ),
    get(
        Op::Content,
        "media.content",
        "/stream/{id}",
        Access::Media,
        &[("u", Kind::Text), ("stream", Kind::Flag)],
        Evidence::Live,
    ),
    get(
        Op::Screenshot,
        "media.screenshot",
        "/screenshots/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
    ),
    get(
        Op::Thumbnail,
        "media.thumbnail",
        "/thumbnails/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
    ),
    get(
        Op::FileIcon,
        "media.icon",
        "/images/file_types/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
    ),
    get(
        Op::Avatar,
        "media.avatar",
        "/avatars/{key}",
        Access::Public,
        &[],
        Evidence::Assumed,
    ),
];

#[derive(Debug, Default)]
pub struct PathValues {
    pub id: Option<u64>,
    pub text: Vec<String>,
}

pub fn find(method: Method, path: &str) -> Option<(&'static Operation, PathValues)> {
    OPERATIONS
        .iter()
        .filter(|operation| operation.method == method)
        .find_map(|operation| Some((operation, match_path(operation.path, path)?)))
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
        assert_eq!((operation.op, values.id), (Op::Subtitles, Some(12)));
        assert!(find(Method::Post, "/v2/files/12/subtitles").is_none());
        assert!(find(Method::Get, "/v2/files/abc/subtitles").is_none());
        assert!(find(Method::Get, "/v2/files/12/subtitles/").is_none());
    }

    #[test]
    fn every_operation_is_reachable_and_has_its_own_name() {
        for operation in OPERATIONS {
            let path = operation.path.replace("{id}", "1").replace(['{', '}'], "");
            let (found, _) = find(operation.method, &path).unwrap();
            assert_eq!(found.name, operation.name);
            let same_name = OPERATIONS
                .iter()
                .filter(|other| other.name == operation.name);
            assert_eq!(same_name.count(), 1, "{}", operation.name);
        }
    }

    #[test]
    fn reports_options_and_values_it_would_ignore() {
        let (operation, _) = find(Method::Get, "/v2/files/list").unwrap();
        let query = values(&[
            ("oauth_token", "x"),
            ("breadcrumbs", "1"),
            ("hidden", "1"),
            ("per_page", "many"),
        ]);
        assert_eq!(
            unknown_options(operation, &query, &values(&[])),
            ["hidden", "per_page"]
        );
        let form = values(&[("parent_id", "0")]);
        assert_eq!(
            unknown_options(operation, &values(&[]), &form),
            ["parent_id"]
        );
    }
}
