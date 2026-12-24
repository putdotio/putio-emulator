//! Rules that keep the bot key, the tap and the license of this repository safe.

use std::fs;
use std::path::Path;

use super::{Result, output};
use crate::putemu::child;

const RELEASE: &str = "workflows/release.yml";
const KEY: &str = "private-key: ${{ secrets.PUTIO_CI_APP_PRIVATE_KEY }}\n";
const CONDITION: &str = "    if: >-
      !cancelled() && github.ref == 'refs/heads/main' && vars.PUTEMU_RELEASES == 'on' &&
      needs.plan.result == 'success' &&
      (needs.install.result == 'success' || needs.plan.outputs.version == '' && needs.plan.outputs.formula == 'missing')
    runs-on: ";
const ACTIONS: [&str; 2] = [
    "actions/download-artifact@",
    "actions/create-github-app-token@",
];
const TOKEN: &str = "          owner: putdotio
          repositories: homebrew-tap
          permission-contents: write
      - name: ";
const REPOSITORY_LICENSE: &str = "UNLICENSED

Copyright (c) put.io

This repository is not licensed for public use, modification, or redistribution.
";

type Files = Vec<(String, String)>;
type Fault<'a> = (&'a str, &'a dyn Fn(&mut Files));

fn workflows(folder: &Path, name: &str, files: &mut Files) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{name}{}", path.file_name().unwrap().to_string_lossy());
        if path.is_dir() {
            workflows(&path, &format!("{name}/"), files);
        } else if name.ends_with(".yml") || name.ends_with(".yaml") {
            files.push((name, fs::read_to_string(path).unwrap()));
        }
    }
}

fn ours() -> Files {
    let mut files = Vec::new();
    workflows(&crate::root().join(".github"), "", &mut files);
    files
}

/// The text of the job that publishes, from its name to the next job.
fn publish_job(files: &Files) -> Result<&str> {
    let (_, text) = files
        .iter()
        .find(|(name, _)| name == RELEASE)
        .ok_or("no release workflow")?;
    let start = text.find("\n  publish:\n").ok_or("no publish job")? + 1;
    let job = &text[start..];
    let end = job
        .match_indices("\n  ")
        .skip(1)
        .find(|(at, _)| !job[at + 3..].starts_with([' ', '\n', '#']))
        .map_or(job.len(), |(at, _)| at + 1);
    Ok(&job[..end])
}

fn check(files: &Files) -> Result<()> {
    let job = publish_job(files)?;
    if job.matches(KEY).count() != 1 {
        return Err("the publish job does not name the bot key once".into());
    }
    let all: usize = files
        .iter()
        .map(|(_, text)| text.to_lowercase().matches("secrets").count())
        .sum();
    if all != 1 {
        return Err("another place names a secret".into());
    }
    if !job.contains(CONDITION) {
        return Err("the publish job does not run only on main and when it is on".into());
    }
    let uses: Vec<_> = job
        .lines()
        .filter_map(|line| line.trim_start_matches([' ', '-']).strip_prefix("uses: "))
        .collect();
    if uses.len() != 2 || !uses.iter().zip(ACTIONS).all(|(at, of)| at.starts_with(of)) {
        return Err("the publish job uses another action".into());
    }
    if ["cargo", "xtask", ".github/"]
        .iter()
        .any(|word| job.contains(word))
    {
        return Err("the publish job runs code of this repository".into());
    }
    if job.matches("permission-").count() != 1 || !job.contains(TOKEN) {
        return Err("the token can do more than write the tap".into());
    }
    Ok(())
}

#[test]
fn only_the_publishing_job_gets_the_bot_key() {
    check(&ours()).unwrap();
}

#[test]
fn the_rule_for_the_bot_key_finds_each_fault() {
    let release = |from: &'static str, to: &'static str| {
        move |files: &mut Files| {
            let (_, text) = files.iter_mut().find(|(name, _)| name == RELEASE).unwrap();
            assert!(text.contains(from), "{from}");
            *text = text.replacen(from, to, 1);
        }
    };
    let new = |text: &'static str| {
        move |files: &mut Files| files.push(("workflows/new.yml".to_owned(), text.to_owned()))
    };
    let faults: [Fault<'_>; 12] = [
        (
            "another place",
            &release(
                "  build:\n",
                "  build:\n    env: { K: '${{ secrets.PUTIO_CI_APP_PRIVATE_KEY }}' }\n",
            ),
        ),
        (
            "another place",
            &new("env: { K: \"${{ SECRETS['PUTIO_CI_APP_PRIVATE_KEY'] }}\" }"),
        ),
        ("another place", &new("    secrets: inherit\n")),
        (
            "only on main",
            &release("github.ref == 'refs/heads/main' && vars", "vars"),
        ),
        (
            "only on main",
            &release(" && vars.PUTEMU_RELEASES == 'on' &&\n", " &&\n"),
        ),
        (
            "another action",
            &release(
                "      - name: Clone the tap\n",
                "      - uses: actions/checkout@v7\n      - name: Clone the tap\n",
            ),
        ),
        (
            "runs code",
            &release(
                "git clone --quiet --depth 1 \"https://github.com/$TAP\" tap\n      - name: Make",
                "cargo xtask x\n      - name: Make",
            ),
        ),
        (
            "can do more",
            &release(
                "repositories: homebrew-tap\n",
                "repositories: homebrew-tap,putio-cli\n",
            ),
        ),
        (
            "can do more",
            &release(
                "permission-contents: write\n",
                "permission-contents: write\n          permission-issues: write\n",
            ),
        ),
        (
            "only on main",
            &release(
                "      !cancelled() && github.ref",
                "      always() || !cancelled() && github.ref",
            ),
        ),
        (
            "another action",
            &release(
                "      - name: Clone the tap\n",
                "  # A comment\n      - uses: actions/checkout@v7\n      - name: Clone the tap\n",
            ),
        ),
        ("no publish job", &release("  publish:\n", "  other:\n")),
    ];
    for (expected, plant) in faults {
        let mut files = ours();
        plant(&mut files);
        let error = check(&files).map_err(|error| error.to_string());
        assert!(
            error.as_ref().is_err_and(|error| error.contains(expected)),
            "{expected}: {error:?}"
        );
    }
}

fn license_changed(text: &str) -> bool {
    text != REPOSITORY_LICENSE
}

#[test]
fn the_license_of_the_repository_stays() {
    let license = fs::read_to_string(crate::root().join("LICENSE")).unwrap();
    assert!(!license_changed(&license));
    let program = fs::read_to_string(crate::root().join("crates/putemu/LICENSE")).unwrap();
    assert!(license_changed(&program));
}

/// Runs the step that commits, as the workflow has it, in a small tap.
#[cfg(unix)]
#[test]
fn a_change_of_the_tap_outside_the_formula_stops() {
    let files = ours();
    let job = publish_job(&files).unwrap();
    let step = job
        .split("- name: Commit only the formula\n")
        .nth(1)
        .unwrap();
    let script: String = step
        .split_once("        run: |\n")
        .unwrap()
        .1
        .lines()
        .take_while(|line| line.starts_with("          "))
        .map(|line| format!("{}\n", line.trim_start()))
        .collect();

    let folder = std::env::temp_dir().join(format!("putemu-tap-{}", std::process::id()));
    for (planted, commits) in [
        (None, 2),
        (Some(("Formula/putio-cli.rb", "changed")), 1),
        (Some(("Formula/new.rb", "new")), 1),
        (Some(("README.md", "changed")), 1),
    ] {
        fs::create_dir_all(folder.join("Formula")).unwrap();
        let write = |file: &str, text: &str| fs::write(folder.join(file), text).unwrap();
        let git = |args: &[&str]| output("git", args, &folder).unwrap();
        write("Formula/putio-cli.rb", "cli");
        write("README.md", "read me");
        git(&["init", "-q"]);
        git(&["add", "--all"]);
        let name = [
            "-c",
            "user.name=Robin",
            "-c",
            "user.email=robin@example.com",
        ];
        git(&[&name[..], &["commit", "-qm", "chore: start"]].concat());
        write("Formula/putemu.rb", "putemu");
        if let Some((file, text)) = planted {
            write(file, text);
        }
        let run = child("bash")
            .args(["-eo", "pipefail", "-c", &script])
            .env("BOT", "robin[bot]")
            .env("TAG", "putemu-v0.0.1")
            .env("GITHUB_OUTPUT", folder.with_extension("out"))
            .current_dir(&folder)
            .output()
            .unwrap();
        assert_eq!(run.status.success(), planted.is_none(), "{planted:?}");
        let made = git(&["rev-list", "--count", "HEAD"]);
        assert_eq!(made.trim(), commits.to_string(), "{planted:?}");
        fs::remove_dir_all(&folder).unwrap();
    }
    let _ = fs::remove_file(folder.with_extension("out"));
}
