use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::putemu::{LIVE_TOKEN, Putemu, target, unknown};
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
    let tests = Command::new("pnpm")
        .args(["exec", "playwright", "test", "--config", PLAYWRIGHT_CONFIG])
        .current_dir(&app)
        .env("PATH", path)
        .env("PUTEMU_URL", &putemu.base)
        .env_remove(LIVE_TOKEN)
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

/// Builds two commits of the web repository and compares the production files.
/// The first commit is built twice: what differs then is a build stamp.
pub fn files(root: &Path, checkout: &Path, before: &str, names: &[&str]) -> Result<()> {
    let apps: Vec<_> = APPS
        .iter()
        .filter(|app| names.is_empty() || names.contains(&app.name))
        .collect();
    if apps.len() < names.len() {
        return Err("the apps are tv, auth and app".into());
    }
    let commit = |name: &str| -> Result<String> {
        let output = Command::new("git")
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
    let [first, second, changed] = built?;

    let mut same = true;
    for (index, app) in apps.iter().enumerate() {
        let (stamps, problems) = compare(&first[index], &second[index], &changed[index]);
        for stamp in stamps {
            println!("stamp  {}: {stamp}", app.name);
        }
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
) -> Result<[Vec<Files>; 3]> {
    let clone = Command::new("git")
        .args(["clone", "--quiet", "--no-checkout"])
        .args([from, copy])
        .status()?;
    if !clone.success() {
        return Err("cannot copy the web repository".into());
    }
    Ok([
        build(copy, before, apps)?,
        build(copy, before, apps)?,
        build(copy, after, apps)?,
    ])
}

fn build(copy: &Path, commit: &str, apps: &[&App]) -> Result<Vec<Files>> {
    let run = |program: &str, args: &[&str]| -> Result<()> {
        let status = Command::new(program)
            .args(args)
            .current_dir(copy)
            .env("PUBLIC_APP_ENVIRONMENT", "production")
            .env_remove(LIVE_TOKEN)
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

/// Returns the build stamps and every other difference. A stamp is a quoted
/// value that differs between two builds of the same commit.
fn compare(first: &Files, second: &Files, changed: &Files) -> (Vec<String>, Vec<String>) {
    let mut stamps = Vec::new();
    let mut problems = Vec::new();
    for path in first.keys().filter(|path| !second.contains_key(*path)) {
        problems.push(format!(
            "{} changes its name on every build",
            path.display()
        ));
    }
    for path in changed.keys().filter(|path| !first.contains_key(*path)) {
        problems.push(format!("{} is new", path.display()));
    }
    for (path, first) in first {
        let name = path.display();
        let Some(changed) = changed.get(path) else {
            problems.push(format!("{name} is gone"));
            continue;
        };
        let second = second.get(path).unwrap_or(first);
        let (first, second, changed) = (lines(first), lines(second), lines(changed));
        if first.len() != second.len() || first.len() != changed.len() {
            problems.push(format!("{name} has another number of lines"));
            continue;
        }
        for (index, line) in first.iter().enumerate() {
            let number = index + 1;
            if *line != second[index] && only_a_value_differs(line, second[index], changed[index]) {
                stamps.push(format!("{name} line {number}"));
            } else if *line != changed[index] {
                problems.push(format!("{name} line {number} differs"));
            }
        }
    }
    (stamps, problems)
}

/// Whether the third line has the same text around the value that changes.
fn only_a_value_differs(first: &[u8], second: &[u8], changed: &[u8]) -> bool {
    let start = first.iter().zip(second).take_while(|(a, b)| a == b).count();
    let end = first[start..]
        .iter()
        .rev()
        .zip(second[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let quote = |byte: &u8| *byte == b'"';
    let (before, after) = (&first[..start], &first[first.len() - end..]);
    let (Some(open), Some(close)) = (before.iter().rposition(quote), after.iter().position(quote))
    else {
        return false;
    };
    let (before, after) = (&before[..=open], &after[close..]);
    changed.len() >= before.len() + after.len()
        && changed.starts_with(before)
        && changed.ends_with(after)
}

fn lines(file: &[u8]) -> Vec<&[u8]> {
    file.split(|byte| *byte == b'\n').collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn finds_unknown_requests_and_a_log_without_its_start() {
        let entry = |number: u64, operation: Value, options: Value| {
            json!({
                "number": number, "method": "GET", "path": "/x",
                "operation": operation, "unknown_options": options,
            })
        };
        let good = entry(1, json!("config"), json!([]));
        assert_eq!(log_problems(&[good]), Vec::<String>::new());
        for bad in [
            entry(1, Value::Null, json!([])),
            entry(1, json!("config"), json!(["hidden"])),
            entry(2, json!("config"), json!([])),
        ] {
            assert_eq!(log_problems(&[bad]).len(), 1);
        }
        assert_eq!(log_problems(&[]).len(), 1);
    }

    #[test]
    fn allows_only_the_lines_that_two_equal_builds_change() {
        let files = |list: &[(&str, &str)]| -> Files {
            list.iter()
                .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
                .collect()
        };
        let first = files(&[("a.js", "x\ny"), ("time.json", "{\n\"at\": \"10:01\",\n}")]);
        let second = files(&[("a.js", "x\ny"), ("time.json", "{\n\"at\": \"10:02\",\n}")]);
        let good = files(&[("a.js", "x\ny"), ("time.json", "{\n\"at\": \"11:30\",\n}")]);
        let (stamps, problems) = compare(&first, &second, &good);
        assert_eq!(stamps, ["time.json line 2"]);
        assert_eq!(problems, Vec::<String>::new());

        for (bad, problem) in [
            (
                files(&[("a.js", "x\nz"), ("time.json", "{\n\"at\": \"11:30\",\n}")]),
                "a.js line 2 differs",
            ),
            (
                files(&[("a.js", "x\ny"), ("time.json", "[\n\"at\": \"11:30\",\n}")]),
                "time.json line 1 differs",
            ),
            (
                files(&[("a.js", "x\ny"), ("time.json", "{\n\"to\": \"11:30\",\n}")]),
                "time.json line 2 differs",
            ),
            (files(&[("a.js", "x\ny")]), "time.json is gone"),
            (
                files(&[
                    ("a.js", "x\ny"),
                    ("b.js", ""),
                    ("time.json", "{\n\"at\": \"11:30\",\n}"),
                ]),
                "b.js is new",
            ),
            (
                files(&[
                    ("a.js", "x\ny\nz"),
                    ("time.json", "{\n\"at\": \"11:30\",\n}"),
                ]),
                "a.js has another number of lines",
            ),
        ] {
            assert_eq!(compare(&first, &second, &bad).1, [problem]);
        }
    }
}
