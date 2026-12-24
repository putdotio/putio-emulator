mod area;
mod clips;
mod compare;
mod fixture;
mod guard;
mod putemu;
mod release;
mod side;
mod web;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <task>

  verify   Check formatting, lints and tests
  compare  Compare putemu with the live API. Needs PUTIO_TEST_TOKEN
  clips    Make the sample files again with ffmpeg

  e2e --web <checkout> [tv] [app]
           Run the browser tests of web TV and of the web app on putemu
  web-files --web <checkout> --before <commit> [tv] [auth] [app]
           Compare the production files of <commit> and HEAD";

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
        ["e2e", "--web", checkout, apps @ ..] => web::e2e(root(), Path::new(checkout), apps),
        [
            "web-files",
            "--web",
            checkout,
            "--before",
            before,
            apps @ ..,
        ] => web::files(root(), Path::new(checkout), before, apps),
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

fn verify() -> Result<(), Box<dyn Error>> {
    for gate in GATES {
        println!("cargo {}", gate.join(" "));
        let status = putemu::child(env!("CARGO")).args(gate).status()?;
        if !status.success() {
            return Err(format!("cargo {} failed: {status}", gate[0]).into());
        }
    }
    Ok(())
}
