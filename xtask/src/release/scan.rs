//! Stops a release that shows something private or misses a license.

use std::fs;
use std::path::Path;

use super::pack::{LIBRARIES, LICENSE, PROGRAM, RUST};
use super::{Result, Target, licenses, output};

const HOMES: [&str; 5] = ["/Users/", "/home/", "/root/", "/_work/", "/var/folders/"];
const PRIVATE_HOSTS: [&str; 3] = [".corp", ".lan", ".local"];
/// Long enough to find them also when a program has no gap after them.
const LONG_PRIVATE_HOSTS: [&str; 4] = [".home.arpa", ".internal", ".intranet", ".ts.net"];
const PUBLIC_HOSTS: [&str; 2] = ["api.put.io", "app.put.io"];
/// Public text may name these repositories and no other one.
const PUBLIC_REPOSITORIES: [&str; 13] = [
    "homebrew-tap",
    "putio-android",
    "putio-cli",
    "putio-emulator",
    "putio-ios",
    "putio-kodi",
    "putio-roku",
    "putio-sdk-kotlin",
    "putio-sdk-swift",
    "putio-sdk-typescript",
    "putio-sync",
    "putio-webextension",
    "tap",
];
const TOKENS: [&str; 10] = [
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "glpat-",
    "npm_",
    "ops_",
    "xoxb-",
    "xoxp-",
];
const TOKEN_LENGTH: usize = 20;
const SYMBOLS: [&[u8]; 4] = [b".symtab\0", b".debug_info\0", b"_ZN4core", b"_RNv"];
const SYSTEM_LIBRARIES: [&[u8]; 3] = [b"/ld-linux", b"/ld-musl", b"libc.so."];

pub fn archive(root: &Path, target: Target, version: &str, folder: &Path) -> Result<()> {
    let name = target.folder(version);
    let file = format!("{name}.tar.gz");
    let mut files: Vec<_> = output("tar", &["-tzf", &file], folder)?
        .lines()
        .map(str::to_owned)
        .collect();
    files.sort();
    let mut expected = vec![format!("{name}/")];
    expected.extend([LIBRARIES, LICENSE, RUST, PROGRAM].map(|file| format!("{name}/{file}")));
    expected.sort();
    if files != expected {
        return Err(format!("{file} holds {files:?}").into());
    }
    bytes(&file, output("tar", &["-tvzf", &file], folder)?.as_bytes())?;

    let open = folder.join(format!("open-{}", target.name));
    fs::create_dir_all(&open)?;
    let result = archive_from(root, target, &file, &open, &name);
    fs::remove_dir_all(&open)?;
    result
}

fn archive_from(root: &Path, target: Target, file: &str, open: &Path, name: &str) -> Result<()> {
    output("tar", &["-xzf", &format!("../{file}")], open)?;
    let read = |part: &str| -> Result<Vec<u8>> {
        let path = open.join(name).join(part);
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(format!("{part} in {file} is not a file").into());
        }
        let content = fs::read(path)?;
        bytes(&format!("{part} in {file}"), &content)?;
        Ok(content)
    };
    program(target, &format!("{PROGRAM} in {file}"), &read(PROGRAM)?)?;
    if read(LICENSE)? != fs::read(root.join("crates/putemu/LICENSE"))? {
        return Err(format!("{file} has another license").into());
    }
    if read(LIBRARIES)? != licenses::libraries(root, target)?.as_bytes() {
        return Err(format!("{file} misses the license of a library").into());
    }
    if read(RUST)? != licenses::rust(root)? {
        return Err(format!("{file} misses the licenses of Rust").into());
    }
    Ok(())
}

/// Checks a packed file for the folders and names of the machine that built it.
pub fn machine(name: &str, content: &[u8], traces: &[String]) -> Result<()> {
    if traces
        .iter()
        .any(|trace| trace.len() > 4 && contains(content, trace.as_bytes()))
    {
        return Err(format!("{name} shows the machine that built it").into());
    }
    Ok(())
}

/// Checks text that people read: the formula, the notes and a title.
pub fn text(name: &str, text: &str) -> Result<()> {
    refuse(name, text, text)?;
    let lower = text.to_lowercase();
    let private = ["putio-", "putdotio/"].into_iter().any(|start| {
        lower.match_indices(start).any(|(at, _)| {
            let from = if start.ends_with('/') {
                at + start.len()
            } else {
                at
            };
            let end = |letter: char| !(letter.is_alphanumeric() || "-_.".contains(letter));
            let repository = lower[from..].split(end).next().unwrap_or_default();
            !PUBLIC_REPOSITORIES.contains(&repository.trim_end_matches('.'))
        })
    });
    if private {
        return Err(format!("{name} has the name of a private repository").into());
    }
    Ok(())
}

/// Checks one title, which also has no link and names no person.
pub fn title(title: &str) -> Result<()> {
    let link = ["://", "www."];
    let link = link.iter().any(|part| title.to_lowercase().contains(part));
    // `<`, `&` and `[` start a tag, a hidden letter and a link.
    let markup = |letter: char| "<>&[]@".contains(letter) || letter.is_control();
    if title.is_empty() || link || title.contains(markup) {
        return Err("it is empty or has a link, a mention, an address or HTML".into());
    }
    text("it", title)
}

fn program(target: Target, name: &str, content: &[u8]) -> Result<()> {
    if SYMBOLS.iter().any(|symbol| contains(content, symbol)) {
        return Err(format!("{name} has symbols").into());
    }
    if target.is_linux() && SYSTEM_LIBRARIES.iter().any(|part| contains(content, part)) {
        return Err(format!("{name} needs a system library").into());
    }
    Ok(())
}

/// Checks any file for a home folder, a private host or a token.
pub fn bytes(name: &str, content: &[u8]) -> Result<()> {
    // A program stores its messages without a gap: `the router.internal error`.
    let text = String::from_utf8_lossy(content);
    refuse(name, &text, &text.replace("internal error", " "))
}

fn refuse(name: &str, text: &str, hosts: &str) -> Result<()> {
    let found = HOMES
        .iter()
        .find(|home| text.contains(**home))
        .map(|_| "a home folder".to_owned())
        .or_else(|| words(hosts).find_map(private));
    match found {
        Some(what) => Err(format!("{name} has {what}").into()),
        None => Ok(()),
    }
}

/// The parts that can be a host, an address, a repository or a token.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| !(letter.is_ascii_alphanumeric() || "-._".contains(letter)))
        .filter(|word| word.len() > 4)
}

fn private(word: &str) -> Option<String> {
    let lower = word.to_lowercase();
    let host = lower.trim_matches('.');
    let long = LONG_PRIVATE_HOSTS
        .iter()
        .any(|end| host.find(end).is_some_and(|at| at > 0));
    if long
        || PRIVATE_HOSTS.iter().any(|end| host.ends_with(end))
        || private_address(host)
        || host.ends_with(".put.io") && !PUBLIC_HOSTS.contains(&host)
    {
        return Some(format!("a private host: {word}"));
    }
    let prefixed = TOKENS.iter().any(|start| {
        word.match_indices(start).any(|(at, _)| {
            let rest = &word.as_bytes()[at + start.len()..];
            rest.len() >= TOKEN_LENGTH
                && rest[..TOKEN_LENGTH]
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        })
    });
    let web_token = word
        .find("eyJ")
        .is_some_and(|at| word[at..].matches('.').count() == 2);
    let capitals = word
        .split(|letter: char| !(letter.is_ascii_uppercase() || letter.is_ascii_digit()))
        .any(|run| {
            run.len() == TOKEN_LENGTH
                && run.contains(|letter: char| letter.is_ascii_digit())
                && run.contains(|letter: char| letter.is_ascii_uppercase())
        });
    // The message never shows it.
    (prefixed || web_token || capitals).then(|| "a token".to_owned())
}

fn private_address(word: &str) -> bool {
    let parts: Vec<u8> = word
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect();
    word.split('.').count() == 4
        && match parts[..] {
            [10, _, _, _] | [192, 168, _, _] => true,
            [172, second, _, _] => (16..32).contains(&second),
            [100, second, _, _] => (64..128).contains(&second),
            _ => false,
        }
}

fn contains(content: &[u8], part: &[u8]) -> bool {
    content.windows(part.len()).any(|window| window == part)
}

#[cfg(test)]
mod tests {
    use super::super::{LINUX_X64, MAC, pack};
    use super::*;

    const VERSION: &str = "0.0.1";

    /// Packs an archive with this program and says why the check refuses it.
    fn refused(target: Target, program: &str, change: impl Fn(&Path)) -> Option<String> {
        let folder = std::env::temp_dir().join(format!(
            "putemu-scan-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let name = target.folder(VERSION);
        let content = folder.join(&name);
        let root = crate::root();
        fs::create_dir_all(&content).unwrap();
        fs::write(content.join(PROGRAM), program).unwrap();
        fs::copy(root.join("crates/putemu/LICENSE"), content.join(LICENSE)).unwrap();
        let libraries = licenses::libraries(root, target).unwrap();
        fs::write(content.join(LIBRARIES), libraries).unwrap();
        fs::write(content.join(RUST), licenses::rust(root).unwrap()).unwrap();
        change(&content);
        pack::pack(&folder, &name).unwrap();
        let result = archive(root, target, VERSION, &folder);
        fs::remove_dir_all(folder).unwrap();
        result.err().map(|error| error.to_string())
    }

    fn cut(file: &Path, part: &str) {
        let text = fs::read_to_string(file).unwrap();
        assert!(text.contains(part));
        fs::write(file, text.replacen(part, "", 1)).unwrap();
    }

    #[test]
    fn stops_an_archive_that_shows_or_misses_something() {
        let fine = "Putio-Client-IP putio-file-id on the router.internal error http://127.0.0.1:7888 http://api.put.io/v2/docs";
        assert_eq!(refused(LINUX_X64, fine, |_| {}), None);
        assert_eq!(refused(MAC, fine, |_| {}), None);
        for (program, expected) in [
            ("at /home/robin/putemu/src/main.rs", "a home folder"),
            ("x\0/Users/robin/.cargo\0", "a home folder"),
            ("/srv/_work/putemu/src/main.rs", "a home folder"),
            ("http://build.example.internal/", "a private host"),
            ("connect to 192.168.1.20:80", "a private host"),
            ("https://secret.put.io", "a private host"),
            ("ghp_abcdefghijklmnopqrstuvwxyz0123456789", "a token"),
            ("token=ABCDEFGHIJ0123456789&x", "a token"),
            ("build.example.internalfailed", "a private host"),
            ("closedABCDEFGHIJ0123456789failed", "a token"),
            ("xeyJhbGciOi.eyJzdWIi.c2lnbmF0dXJl", "a token"),
            ("\0__RNvCs1234_4core\0", "symbols"),
            ("\0.symtab\0.strtab\0", "symbols"),
            ("/lib64/ld-linux-x86-64.so.2", "a system library"),
        ] {
            let error = refused(LINUX_X64, program, |_| {}).unwrap_or_default();
            assert!(error.contains(expected), "{program}: {error}");
        }
        for (part, expected) in [
            ("- tokio 1", "the license of a library"),
            ("- musl\n", "the license of a library"),
        ] {
            let error = refused(LINUX_X64, fine, |content| {
                cut(&content.join(LIBRARIES), part);
            });
            assert!(error.unwrap_or_default().contains(expected), "{part}");
        }
        let other = refused(LINUX_X64, fine, |content| {
            cut(&content.join(LICENSE), "MIT License");
        });
        assert!(other.unwrap_or_default().contains("another license"));
        let more = refused(LINUX_X64, fine, |content| {
            fs::write(content.join("notes.txt"), "x").unwrap();
        });
        assert!(more.unwrap_or_default().contains("holds"));
    }

    #[test]
    fn stops_a_file_that_shows_its_machine() {
        let traces = [
            "/srv/build".to_owned(),
            "robins-mac".to_owned(),
            String::new(),
        ];
        assert!(machine("x", b"putemu/src/main.rs", &traces).is_ok());
        assert!(machine("x", b"\0/srv/build/src/main.rs", &traces).is_err());
        assert!(machine("x", b"built on robins-mac", &traces).is_err());
    }

    #[test]
    fn stops_text_that_names_a_private_repository_or_host() {
        assert!(text("x", "Play a video with putio-cli or #tags").is_ok());
        assert!(text("x", "See putdotio/putio-emulator").is_ok());
        for bad in [
            "Read from build.example.internal error pages",
            "see putdotio/putio-secret",
            "Play a video in putio-secret",
            "Play a video in putio-cli-something",
        ] {
            assert!(text("x", bad).is_err(), "{bad}");
        }
    }
}
