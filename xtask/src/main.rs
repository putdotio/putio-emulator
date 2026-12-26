mod area;
mod clips;
mod compare;
mod fixture;
mod guard;
mod putemu;
mod release;
mod side;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <task>

  verify   Check formatting, lints and tests
  compare  Compare putemu with the live API. Needs PUTIO_TEST_TOKEN
  clips    Make the sample video again with ffmpeg";

const GATES: [&[&str]; 3] = [
    &["fmt", "--all", "--check"],
    &[
        "clippy",
        "--workspace",
        "--all-targets",
        "--locked",
        "--",
        "-Dwarnings",
    ],
    &["test", "--workspace", "--locked"],
];

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["verify"] => verify(),
        ["compare"] => compare::live(root()),
        ["clips"] => clips::generate(root()),
        ["release", args @ ..] => release::run(root(), args),
        _ => {
            eprintln!("{USAGE}{}", release::USAGE);
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {error}", args[0]);
            ExitCode::FAILURE
        }
    }
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or(Path::new("."))
}

/// They need the program that the tests of `GATES` build.
const NPM_GATES: [&[&str]; 4] = [
    &["ci", "--silent", "--ignore-scripts"],
    &["run", "--silent", "check"],
    &["run", "--silent", "build"],
    &["test", "--silent"],
];

fn verify() -> Result<(), Box<dyn Error>> {
    for gate in GATES {
        println!("cargo {}", gate.join(" "));
        let status = putemu::child(env!("CARGO")).args(gate).status()?;
        if !status.success() {
            return Err(format!("cargo {} failed: {status}", gate[0]).into());
        }
    }
    for gate in NPM_GATES {
        println!("npm {}", gate.join(" "));
        let status = putemu::child("npm")
            .args(gate)
            .env("PUTEMU", putemu::program(root()))
            .current_dir(root().join("npm"))
            .status()
            .map_err(|error| format!("cannot run npm: {error}. Install Node.js"))?;
        if !status.success() {
            return Err(format!("npm {} failed: {status}", gate.join(" ")).into());
        }
    }
    Ok(())
}
