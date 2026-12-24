use std::process::{Command, ExitCode};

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
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 1 || args[0] != "verify" {
        eprintln!("Usage: cargo xtask verify");
        return ExitCode::from(2);
    }
    for gate in GATES {
        println!("cargo {}", gate.join(" "));
        match Command::new(env!("CARGO")).args(gate).status() {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!("cargo {} failed: {status}", gate[0]);
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("cargo {} did not start: {error}", gate[0]);
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
