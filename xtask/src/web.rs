use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::putemu::{Putemu, child, target, unknown};
use crate::side::Result;

const PLAYWRIGHT_CONFIG: &str = "playwright.putemu.config.ts";

const PLAYER_TEST: &str = "e2e/players/outage.putemu.ts";

/// A real bug of the web app: one failed stream request ended the video.
const BROKEN: &str = "ff45fb034";
const FIXED: &str = "22941f0f6";
const REPEATS: usize = 3;

/// The web app asks for these on every page. No player needs them.
const NOT_ANSWERED: [(&str, &str); 4] = [
    ("/v2/friends/waiting-requests-count", "comes with sharing"),
    ("/v2/ifttt-client/status", "is not on a main screen"),
    ("/v2/payment/info", "is about payments"),
    ("/v2/transfers/count", "comes with transfers"),
];

/// Runs browser tests on a fresh `putemu`.
pub fn e2e(root: &Path, checkout: &Path, names: &[&str]) -> Result<()> {
    if names.iter().any(|name| !["tv", "app"].contains(name)) {
        return Err("the browser tests are tv and app".into());
    }
    let wants = |name: &str| names.is_empty() || names.contains(&name);
    let putemu = Putemu::start(root)?;
    let mut problems = Vec::new();
    if wants("tv") {
        let tests = playwright(&putemu, &checkout.join("apps/tv"))?.status()?;
        if !tests.success() {
            problems.push(format!("tv: {tests}"));
        }
        problems.extend(log_problems(&putemu.run("log")?));
    }
    if wants("app") {
        let copy = Copy::new(root, checkout)?;
        for (commit, is_broken) in [("HEAD", false), (BROKEN, true), (FIXED, false)] {
            println!("app at {commit}");
            let found = replay(&putemu, checkout, &copy, commit, is_broken)?;
            problems.extend(
                found
                    .iter()
                    .map(|found| format!("app at {commit}: {found}")),
            );
        }
    }
    for problem in &problems {
        println!("putemu: {problem}");
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("the browser tests have {} problems", problems.len()).into())
    }
}

fn playwright(putemu: &Putemu, app: &Path) -> Result<Command> {
    if !app.join(PLAYWRIGHT_CONFIG).is_file() {
        return Err(format!("{} has no {PLAYWRIGHT_CONFIG}", app.display()).into());
    }
    let mut path = OsString::from(putemu.folder());
    if let Some(rest) = std::env::var_os("PATH") {
        path.push(if cfg!(windows) { ";" } else { ":" });
        path.push(rest);
    }
    let mut command = child("pnpm");
    command
        .args(["exec", "playwright", "test", "--config", PLAYWRIGHT_CONFIG])
        .current_dir(app)
        .env("PATH", path)
        .env("PUTEMU_URL", &putemu.base)
        .env("PUTEMU_TOKEN", &putemu.token);
    Ok(command)
}

/// Builds the web app of a commit and runs the player test of the checkout on it.
fn replay(
    putemu: &Putemu,
    checkout: &Path,
    copy: &Copy,
    commit: &str,
    is_broken: bool,
) -> Result<Vec<String>> {
    copy.checkout(commit)?;
    copy.build("@putdotio/app", &[("PUBLIC_PUTIO_API_URL", &putemu.base)])?;
    let app = copy.0.join("apps/app");
    for file in [PLAYWRIGHT_CONFIG, PLAYER_TEST] {
        fs::copy(checkout.join("apps/app").join(file), app.join(file))?;
    }
    let report = app.join("putemu-report.json");
    playwright(putemu, &app)?
        .args(["--reporter=list,json", &format!("--repeat-each={REPEATS}")])
        .env("PLAYWRIGHT_JSON_OUTPUT_NAME", &report)
        .status()?;
    let passes = passes(&serde_json::from_slice(&fs::read(&report)?)?);
    let mut problems = replay_problems(&passes, is_broken);
    let mut log = putemu.run("log")?;
    log.retain(|entry| !is_left_out(entry));
    problems.extend(log_problems(&log));
    Ok(problems)
}

fn is_left_out(entry: &Value) -> bool {
    let path = NOT_ANSWERED.iter().any(|(path, _)| entry["path"] == *path);
    path && entry["method"] == "GET" && entry["operation"].is_null()
}

/// How often each test passed and failed.
type Passes = BTreeMap<String, [usize; 2]>;

fn passes(suite: &Value) -> Passes {
    let list = |name: &str| suite[name].as_array().map_or(&[][..], Vec::as_slice);
    let mut passes = Passes::new();
    for spec in list("specs") {
        let title = spec["title"].as_str().unwrap_or_default();
        let count = passes.entry(title.to_owned()).or_default();
        for test in spec["tests"].as_array().map_or(&[][..], Vec::as_slice) {
            count[usize::from(test["status"] != "expected")] += 1;
        }
    }
    for suite in list("suites") {
        for (title, [passed, failed]) in self::passes(suite) {
            let sum = passes.entry(title).or_default();
            sum[0] += passed;
            sum[1] += failed;
        }
    }
    passes
}

/// The bug fails only its own test, each time. All else has to pass.
fn replay_problems(passes: &Passes, is_broken: bool) -> Vec<String> {
    let bug = if is_broken {
        [0, REPEATS]
    } else {
        [REPEATS, 0]
    };
    let expected = Passes::from([
        ("plays a stream that answers".to_owned(), [REPEATS, 0]),
        ("plays a stream that fails once".to_owned(), bug),
    ]);
    if *passes == expected {
        Vec::new()
    } else {
        vec![format!(
            "[passed, failed] is {passes:?} and not {expected:?}"
        )]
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
    let copy = Copy::new(root, checkout)?;
    let first = build(&copy, &before, &apps)?;
    let changed = build(&copy, &after, &apps)?;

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

/// A second checkout of the web repository, for builds. It goes away with this value.
struct Copy(PathBuf);

impl Copy {
    fn new(root: &Path, checkout: &Path) -> Result<Self> {
        let copy = Self(target(root).join(format!("web-{}", std::process::id())));
        let clone = child("git")
            .args(["clone", "--quiet", "--no-checkout"])
            .args([&checkout.canonicalize()?, &copy.0])
            .status()?;
        if clone.success() {
            Ok(copy)
        } else {
            Err("cannot copy the web repository".into())
        }
    }

    fn checkout(&self, commit: &str) -> Result<()> {
        let checkout = ["checkout", "--quiet", "--force", "--detach", commit];
        self.run("git", &checkout, &[])?;
        self.run("git", &["clean", "-ffdxq"], &[])?;
        self.run("pnpm", &["install", "--frozen-lockfile", "--silent"], &[])
    }

    fn build(&self, package: &str, settings: &[(&str, &str)]) -> Result<()> {
        let build = ["exec", "vp", "run", "--no-cache", "-F", package, "build"];
        self.run("pnpm", &build, settings)
    }

    fn run(&self, program: &str, args: &[&str], settings: &[(&str, &str)]) -> Result<()> {
        let status = child(program)
            .args(args)
            .current_dir(&self.0)
            .env("PUBLIC_APP_ENVIRONMENT", "production")
            .envs(settings.iter().copied())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{program} {} failed: {status}", args.join(" ")).into())
        }
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn build(copy: &Copy, commit: &str, apps: &[&App]) -> Result<Vec<Files>> {
    copy.checkout(commit)?;
    apps.iter()
        .map(|app| {
            copy.build(app.package, &[])?;
            let output = copy.0.join("apps").join(app.name).join(app.output);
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
    fn leaves_out_only_the_listed_requests() {
        let entry = |method: &str, path: &str, operation: Value| {
            is_left_out(&json!({ "method": method, "path": path, "operation": operation }))
        };
        assert!(entry("GET", "/v2/payment/info", Value::Null));
        assert!(!entry("POST", "/v2/payment/info", Value::Null));
        assert!(!entry("GET", "/v2/payment/plans", Value::Null));
        assert!(!entry("GET", "/v2/payment/info", json!("payment.info")));
    }

    #[test]
    fn a_replay_needs_the_bug_and_nothing_else() {
        let report = |answers: &[bool], fails_once: &[bool]| {
            let spec = |title: &str, all: &[bool]| {
                let status = |passed: &bool| if *passed { "expected" } else { "unexpected" };
                let test = |passed| json!({ "status": status(passed) });
                json!({ "title": title, "tests": all.iter().map(test).collect::<Vec<_>>() })
            };
            let answers = spec("plays a stream that answers", answers);
            let fails_once = spec("plays a stream that fails once", fails_once);
            passes(&json!({ "suites": [{ "specs": [answers] }, { "specs": [fails_once] }] }))
        };
        let (good, bad) = ([true; 3], [false; 3]);
        assert!(replay_problems(&report(&good, &good), false).is_empty());
        assert!(replay_problems(&report(&good, &bad), true).is_empty());
        for (passes, is_broken) in [
            (report(&good, &good), true),
            (report(&good, &bad), false),
            (report(&bad, &bad), true),
            (report(&good, &[false, true, false]), true),
            (report(&good, &bad[..2]), true),
            (Passes::new(), false),
        ] {
            assert_eq!(replay_problems(&passes, is_broken).len(), 1, "{passes:?}");
        }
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
