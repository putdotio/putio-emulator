use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::putemu::{Putemu, child, target, unknown};
use crate::side::Result;

const PLAYWRIGHT_CONFIG: &str = "playwright.putemu.config.ts";

/// Runs the browser tests of web TV on a fresh `putemu`.
pub fn e2e(root: &Path, checkout: &Path) -> Result<()> {
    let app = checkout.join("apps/tv");
    if !app.join(PLAYWRIGHT_CONFIG).is_file() {
        return Err(format!("{} has no {PLAYWRIGHT_CONFIG}", app.display()).into());
    }
    let putemu = Putemu::start(root)?;
    let mut path = OsString::from(putemu.folder());
    if let Some(rest) = std::env::var_os("PATH") {
        path.push(if cfg!(windows) { ";" } else { ":" });
        path.push(rest);
    }
    let tests = child("pnpm")
        .args(["exec", "playwright", "test", "--config", PLAYWRIGHT_CONFIG])
        .current_dir(&app)
        .env("PATH", path)
        .env("PUTEMU_URL", &putemu.base)
        .status()?;
    let problems = log_problems(&putemu.run("log")?);
    for problem in &problems {
        println!("putemu: {problem}");
    }
    if tests.success() && problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "browser tests: {tests}, problems in the log: {}",
            problems.len()
        )
        .into())
    }
}

fn log_problems(log: &[Value]) -> Vec<String> {
    let mut problems = unknown(log);
    match log.first().map(|entry| &entry["number"]) {
        None => problems.push("the log is empty".to_owned()),
        Some(number) if *number != 1 => {
            problems.push(format!("the log starts at request {number}"));
        }
        Some(_) => {}
    }
    problems
}

struct App {
    name: &'static str,
    package: &'static str,
    output: &'static str,
}

const APPS: [App; 3] = [
    App {
        name: "tv",
        package: "@putdotio/tv",
        output: "dist",
    },
    App {
        name: "auth",
        package: "@putdotio/auth-app",
        output: ".output",
    },
    App {
        name: "app",
        package: "@putdotio/app",
        output: "dist",
    },
];

type Files = BTreeMap<PathBuf, Vec<u8>>;

/// The auth build writes its time into this file. Nothing else may differ.
const STAMPED: (&str, &str) = ("auth", "nitro.json");
const STAMP: &[u8] = b"\"date\": \"";

/// Builds two commits of the web repository and compares the production files.
pub fn files(root: &Path, checkout: &Path, before: &str, names: &[&str]) -> Result<()> {
    let apps: Vec<_> = APPS
        .iter()
        .filter(|app| names.is_empty() || names.contains(&app.name))
        .collect();
    if apps.len() < names.len() {
        return Err("the apps are tv, auth and app".into());
    }
    let commit = |name: &str| -> Result<String> {
        let output = child("git")
            .args(["rev-parse", "--verify", &format!("{name}^{{commit}}")])
            .current_dir(checkout)
            .output()?;
        if !output.status.success() {
            return Err(format!("the web repository has no commit {name}").into());
        }
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    };
    let (before, after) = (commit(before)?, commit("HEAD")?);

    // The builds share one folder, because some of them depend on their path.
    let copy = target(root).join(format!("web-files-{}", std::process::id()));
    let built = build_all(&checkout.canonicalize()?, &copy, &before, &after, &apps);
    if copy.exists() {
        fs::remove_dir_all(&copy)?;
    }
    let [first, changed] = built?;

    let mut same = true;
    for (index, app) in apps.iter().enumerate() {
        let problems = compare(app.name, &first[index], &changed[index]);
        for problem in &problems {
            println!("NEW    {}: {problem}", app.name);
        }
        println!("{}: {} files", app.name, changed[index].len());
        same &= problems.is_empty();
    }
    if same {
        Ok(())
    } else {
        Err("the production files are not the same".into())
    }
}

fn build_all(
    from: &Path,
    copy: &Path,
    before: &str,
    after: &str,
    apps: &[&App],
) -> Result<[Vec<Files>; 2]> {
    let clone = child("git")
        .args(["clone", "--quiet", "--no-checkout"])
        .args([from, copy])
        .status()?;
    if !clone.success() {
        return Err("cannot copy the web repository".into());
    }
    Ok([build(copy, before, apps)?, build(copy, after, apps)?])
}

fn build(copy: &Path, commit: &str, apps: &[&App]) -> Result<Vec<Files>> {
    let run = |program: &str, args: &[&str]| -> Result<()> {
        let status = child(program)
            .args(args)
            .current_dir(copy)
            .env("PUBLIC_APP_ENVIRONMENT", "production")
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} {} failed: {status}", args.join(" ")).into())
        }
    };
    run(
        "git",
        &["checkout", "--quiet", "--force", "--detach", commit],
    )?;
    run("git", &["clean", "-ffdxq"])?;
    run("pnpm", &["install", "--frozen-lockfile", "--silent"])?;
    apps.iter()
        .map(|app| {
            let build = [
                "exec",
                "vp",
                "run",
                "--no-cache",
                "-F",
                app.package,
                "build",
            ];
            run("pnpm", &build)?;
            let output = copy.join("apps").join(app.name).join(app.output);
            let mut files = Files::new();
            read(&output, &output, &mut files)?;
            if files.is_empty() {
                return Err(format!("{} has no production files", app.name).into());
            }
            Ok(files)
        })
        .collect()
}

fn read(top: &Path, folder: &Path, files: &mut Files) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            read(top, &path, files)?;
        } else {
            files.insert(path.strip_prefix(top)?.to_owned(), fs::read(&path)?);
        }
    }
    Ok(())
}

/// Returns every difference except the time of the auth build.
fn compare(app: &str, first: &Files, changed: &Files) -> Vec<String> {
    let mut problems = Vec::new();
    for path in changed.keys().filter(|path| !first.contains_key(*path)) {
        problems.push(format!("{} is new", path.display()));
    }
    for (path, first) in first {
        let Some(changed) = changed.get(path) else {
            problems.push(format!("{} is gone", path.display()));
            continue;
        };
        let only_time = (app, path.as_path()) == (STAMPED.0, Path::new(STAMPED.1))
            && around_time(first).is_some()
            && around_time(first) == around_time(changed);
        if first != changed && !only_time {
            problems.push(format!("{} differs", path.display()));
        }
    }
    problems
}

/// What is before and after the time in the file, if it has one.
fn around_time(file: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = file.windows(STAMP.len()).position(|part| part == STAMP)?;
    let (before, rest) = file.split_at(start + STAMP.len());
    let (time, after) = rest.split_at_checked("2026-01-05T12:00:00.000Z".len())?;
    let is_time = |byte: &u8| byte.is_ascii_digit() || b"-:.TZ".contains(byte);
    time.iter().all(is_time).then_some((before, after))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn finds_unknown_requests_and_a_log_without_its_start() {
        let entry = |number: u64, unknown: bool| {
            json!({
                "number": number, "method": "GET", "path": "/x",
                "unknown_options": [], "unknown": unknown,
            })
        };
        let good = entry(1, false);
        assert_eq!(log_problems(&[good]), Vec::<String>::new());
        for bad in [entry(1, true), entry(2, false)] {
            assert_eq!(log_problems(&[bad]).len(), 1);
        }
        assert_eq!(log_problems(&[]).len(), 1);
    }

    #[test]
    fn allows_only_the_time_of_the_auth_build() {
        let files = |list: &[(&str, &str)]| -> Files {
            list.iter()
                .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
                .collect()
        };
        let nitro = |line: &str| format!("{{\n  {line}\n  \"preset\": \"node\"\n}}");
        let old = nitro("\"date\": \"2026-01-05T12:00:00.000Z\",");
        let new = nitro("\"date\": \"2026-01-06T09:30:00.000Z\",");
        let first = files(&[("a.js", "x"), ("nitro.json", &old)]);
        let good = files(&[("a.js", "x"), ("nitro.json", &new)]);
        assert_eq!(compare("auth", &first, &good), Vec::<String>::new());
        assert_eq!(compare("app", &first, &good), ["nitro.json differs"]);
        let timeless = files(&[("nitro.json", &nitro(""))]);
        assert_eq!(compare("auth", &timeless, &timeless), Vec::<String>::new());

        for line in [
            "\"date\": \"2026-01-06T09:30:00.000Z\", \"more\": \"x\",",
            "\"date\": \"another text\",",
            "\"date\": \"\",",
            "\"time\": \"2026-01-05T12:00:00.000Z\",",
            "",
        ] {
            let bad = files(&[("a.js", "x"), ("nitro.json", &nitro(line))]);
            assert_eq!(
                compare("auth", &first, &bad),
                ["nitro.json differs"],
                "{line}"
            );
        }
        for (bad, problem) in [
            (
                files(&[("a.js", "y"), ("nitro.json", &old)]),
                "a.js differs",
            ),
            (files(&[("a.js", "x")]), "nitro.json is gone"),
            (
                files(&[("a.js", "x"), ("b.js", ""), ("nitro.json", &old)]),
                "b.js is new",
            ),
        ] {
            assert_eq!(compare("auth", &first, &bad), [problem]);
        }
    }
}
