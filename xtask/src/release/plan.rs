//! Reads the next version and its notes from the commit titles.

use std::fmt;
use std::ops::Range;
use std::path::Path;

use super::{Result, output, scan};

/// Only a commit that changes one of these changes what users install.
const PROGRAM: [&str; 6] = [
    "Cargo.toml",
    "crates/putemu/Cargo.toml",
    "crates/putemu/assets",
    "crates/putemu/situations",
    "crates/putemu/src",
    "xtask/src/release/putemu.rb",
];
const FIRST: Version = Version([0, 1, 0]);
const FIRST_NOTES: &str = include_str!("first.md");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version([u64; 3]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Fix,
    Feature,
    Breaking,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self> {
        let parts = text
            .split('.')
            .map(str::parse)
            .collect::<Result<Vec<u64>, _>>()
            .ok()
            .and_then(|parts| <[u64; 3]>::try_from(parts).ok())
            .map(Self)
            .filter(|version| version.to_string() == text);
        parts.ok_or_else(|| format!("{text} is not a version").into())
    }

    /// Before 1.0.0 a breaking change raises the second number.
    fn after(self, kind: Kind) -> Self {
        let Self([major, minor, patch]) = self;
        match kind {
            Kind::Breaking if major > 0 => Self([major + 1, 0, 0]),
            Kind::Breaking | Kind::Feature => Self([major, minor + 1, 0]),
            Kind::Fix => Self([major, minor, patch + 1]),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self([major, minor, patch]) = self;
        write!(out, "{major}.{minor}.{patch}")
    }
}

pub fn next(
    root: &Path,
    last: Option<(Version, &str)>,
    rehearse: bool,
) -> Result<Option<(Version, String)>> {
    let Some((version, commit)) = last else {
        return Ok(Some((FIRST, FIRST_NOTES.to_owned())));
    };
    output(
        "git",
        &["merge-base", "--is-ancestor", commit, "HEAD"],
        root,
    )
    .map_err(|_| "the commit of the last release is not in this history")?;
    let range = format!("{commit}..HEAD");
    let mut args = vec!["log", "--reverse", "--format=%s", &range, "--"];
    args.extend(PROGRAM);
    let titles = output("git", &args, root)?;
    let changes: Vec<_> = titles.lines().filter_map(change).collect();
    Ok(match changes.iter().map(|(kind, _)| *kind).max() {
        Some(kind) => Some((version.after(kind), notes(&changes))),
        None if rehearse => Some((version.after(Kind::Fix), "A rehearsal.\n".to_owned())),
        None => None,
    })
}

/// Reads a title such as `feat(scope)!: text (#1)`. A title that changes
/// nothing for users gives nothing.
fn change(title: &str) -> Option<(Kind, String)> {
    let (head, text) = title.split_once(": ")?;
    let (head, breaking) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (name, scope) = match head.split_once('(') {
        Some((name, scope)) => (name, scope.strip_suffix(')')?),
        None => (head, ""),
    };
    let kind = match name {
        _ if scope == "deps" => return None,
        _ if breaking => Kind::Breaking,
        "feat" => Kind::Feature,
        "fix" => Kind::Fix,
        _ => return None,
    };
    Some((kind, sentence(text)))
}

/// Cuts every number of an issue and starts with a capital letter.
fn sentence(title: &str) -> String {
    let mut text = title.to_owned();
    while let Some(number) = issue(&text) {
        text.replace_range(number, "");
    }
    let mut letters = text.trim().chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Finds a number such as `#1`, with the whole bracket around it.
fn issue(text: &str) -> Option<Range<usize>> {
    text.match_indices('#').find_map(|(at, _)| {
        let after = text[at + 1..].trim_start_matches(|letter: char| letter.is_ascii_digit());
        let end = text.len() - after.len();
        if end == at + 1 || after.starts_with(char::is_alphanumeric) {
            return None;
        }
        let bracket = ['(', ')'];
        let open = text[..at].rfind(bracket);
        let open = open.filter(|open| text[*open..].starts_with('('));
        let close = after.find(bracket);
        let close = close.filter(|close| after[*close..].starts_with(')'));
        let (start, end) = open
            .zip(close)
            .map_or((at, end), |(open, close)| (open, end + close + 1));
        Some(text[..start].trim_end().len()..end)
    })
}

/// A title that is not fit for the public still counts for the version.
fn notes(changes: &[(Kind, String)]) -> String {
    let fit = |text: &String| match scan::title(text) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("Left out of the notes: {text} ({error})");
            false
        }
    };
    let changes: Vec<_> = changes.iter().filter(|(_, text)| fit(text)).collect();
    let sections = [
        (Kind::Breaking, "Breaking changes"),
        (Kind::Feature, "New"),
        (Kind::Fix, "Fixed"),
    ];
    let mut notes = Vec::new();
    for (kind, name) in sections {
        let lines: String = changes
            .iter()
            .filter(|(of, _)| *of == kind)
            .map(|(_, text)| format!("- {text}\n"))
            .collect();
        if !lines.is_empty() {
            notes.push(format!("## {name}\n\n{lines}"));
        }
    }
    if notes.is_empty() {
        return "Other changes\n".to_owned();
    }
    notes.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_type_of_a_title_decides_the_version() {
        for (title, expected) in [
            ("feat: play a video (#4)", Some("0.3.0")),
            ("fix(auth): refuse an old code (#5)", Some("0.2.6")),
            ("feat!: rename a command", Some("0.3.0")),
            ("refactor(cli)!: rename a command", Some("0.3.0")),
            ("fix(deps): update rust crate axum to v1 (#6)", None),
            ("chore(deps): update rust crate axum", None),
            ("test: ask more (#7)", None),
            ("Merge a branch", None),
        ] {
            let last = Version::parse("0.2.5").unwrap();
            let next = change(title).map(|(kind, _)| last.after(kind).to_string());
            assert_eq!(next.as_deref(), expected, "{title}");
        }
        let stable = Version::parse("1.2.3").unwrap();
        assert_eq!(stable.after(Kind::Breaking).to_string(), "2.0.0");
        for text in ["1.2", "01.2.3", "1.2.3-rc.1", "v1.2.3", ""] {
            assert!(Version::parse(text).is_err(), "{text}");
        }
    }

    fn notes_of(titles: &[&str]) -> String {
        let changes: Vec<_> = titles.iter().copied().filter_map(change).collect();
        assert_eq!(changes.len(), titles.len());
        let notes = notes(&changes);
        scan::text("the notes", &notes).unwrap();
        notes
    }

    #[test]
    fn the_notes_hold_no_number_of_an_issue() {
        assert_eq!(
            notes_of(&[
                "fix: keep (#1) here (#12)",
                "fix: show error #404 again",
                "fix: stop two crashes (#12, #13)",
                "fix: end a reply (fixes #12)",
                "fix: show the color #1a2b3c",
                "fix: read #tags in putio-cli",
                "feat: play a video (#4)",
            ]),
            "## New\n\n- Play a video\n\n## Fixed\n\n- Keep here\n- Show error again\n\
             - Stop two crashes\n- End a reply\n- Show the color #1a2b3c\n\
             - Read #tags in putio-cli\n"
        );
    }

    #[test]
    fn a_title_that_is_not_fit_for_the_public_blocks_nothing() {
        for bad in [
            "fix: follow https://example.com/page",
            "fix: follow www.example.com",
            "fix: follow WWW.example.com",
            "fix: show a hint <a href=\"//example.com\">here</a>",
            "fix: follow https&colon;//example.com",
            "fix: follow [this][1]",
            "fix: follow [this](page)",
            "fix: thank @robin",
            "fix: write to robin@example.com",
            "fix: play in putio-secret",
            "fix: play in putio-cli-something",
            "fix: play in putdotio/secret",
            "fix: ask secret.put.io",
            "fix: ask build.example.internal error pages",
            "fix: read /home/robin/file",
            "fix: (#12)",
            "fix: (#12, #13)",
        ] {
            assert_eq!(notes_of(&[bad]), "Other changes\n", "{bad}");
            assert_eq!(
                notes_of(&[bad, "feat: play a video"]),
                "## New\n\n- Play a video\n",
                "{bad}"
            );
        }
    }

    #[test]
    fn the_first_notes_are_fit_for_the_public() {
        scan::text("the first notes", FIRST_NOTES).unwrap();
    }

    #[test]
    fn only_a_change_of_the_program_makes_a_release() {
        let folder = std::env::temp_dir().join(format!("putemu-plan-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("crates/putemu/src")).unwrap();
        let git = |args: &[&str]| output("git", args, &folder).unwrap().trim().to_owned();
        git(&["init", "-q"]);
        let commit = |file: &str, title: &str| {
            std::fs::write(folder.join(file), title).unwrap();
            git(&["add", "-A"]);
            git(&[
                "-c",
                "user.name=Robin",
                "-c",
                "user.email=robin@example.com",
                "commit",
                "-qm",
                title,
            ]);
            git(&["rev-parse", "HEAD"])
        };
        let first = commit("crates/putemu/src/main.rs", "feat: start");
        let last = Some((Version::parse("0.1.0").unwrap(), first.as_str()));
        commit("tool.rs", "feat: compare more");
        commit("crates/putemu/src/main.rs", "refactor: move code");
        assert_eq!(next(&folder, last, false).unwrap(), None);
        let (version, _) = next(&folder, last, true).unwrap().unwrap();
        assert_eq!(version.to_string(), "0.1.1");
        commit("crates/putemu/src/main.rs", "fix: end a reply");
        let (version, notes) = next(&folder, last, false).unwrap().unwrap();
        assert_eq!(version.to_string(), "0.1.1");
        assert_eq!(notes, "## Fixed\n\n- End a reply\n");
        commit("Cargo.toml", "feat: ask @robin for a smaller program");
        let (version, notes) = next(&folder, last, false).unwrap().unwrap();
        assert_eq!(version.to_string(), "0.2.0");
        assert_eq!(notes, "## Fixed\n\n- End a reply\n");
        let unknown = Some((Version::parse("0.1.0").unwrap(), "0000000"));
        assert!(next(&folder, unknown, false).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
