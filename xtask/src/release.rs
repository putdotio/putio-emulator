//! Makes the public release of `putemu`. Only the workflow publishes it.

mod formula;
#[cfg(test)]
mod gate;
mod licenses;
mod npm;
mod pack;
mod plan;
mod scan;

use std::error::Error;
use std::fs;
use std::path::Path;

use crate::putemu::child;

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

pub const USAGE: &str = "
  release plan <folder> [<version> <commit>] [--rehearse]
           Print the next version and write its notes. The version and the
           commit are those of the last release
  release build <version> <folder> <system>
           Build the archive for linux-arm64, linux-x64 or macos-arm64
  release formula <version> <folder>
           Print the formula for the three archives in the folder
  release finish <version> <folder>
           Write the formula, then check the three archives and all public text
  release npm <version> <folder>
           Pack the three archives for npm, then install and use the packages";

/// A system that gets an archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: &'static str,
    pub triple: &'static str,
}

pub const MAC: Target = Target {
    name: "macos-arm64",
    triple: "aarch64-apple-darwin",
};
pub const LINUX_ARM: Target = Target {
    name: "linux-arm64",
    triple: "aarch64-unknown-linux-musl",
};
pub const LINUX_X64: Target = Target {
    name: "linux-x64",
    triple: "x86_64-unknown-linux-musl",
};
const TARGETS: [Target; 3] = [MAC, LINUX_ARM, LINUX_X64];

impl Target {
    fn is_linux(self) -> bool {
        self != MAC
    }

    fn is_native(self) -> bool {
        self.triple.starts_with(std::env::consts::ARCH)
            && self.is_linux() == cfg!(target_os = "linux")
    }

    fn folder(self, version: &str) -> String {
        format!("putemu-{version}-{}", self.name)
    }
}

pub fn run(root: &Path, args: &[&str]) -> Result<()> {
    match args {
        ["plan", folder, rest @ ..] => {
            let rehearse = rest.last() == Some(&"--rehearse");
            let last = match &rest[..rest.len() - usize::from(rehearse)] {
                [] => None,
                [version, commit] => Some((plan::Version::parse(version)?, *commit)),
                _ => return Err("the last release needs a version and a commit".into()),
            };
            if let Some((version, notes)) = plan::next(root, last, rehearse)? {
                fs::create_dir_all(folder)?;
                fs::write(Path::new(folder).join("notes.md"), notes)?;
                println!("version={version}");
            }
            Ok(())
        }
        ["build", version, folder, system] => {
            plan::Version::parse(version)?;
            pack::build(root, version, Path::new(folder), system)
        }
        ["formula", version, folder] => {
            plan::Version::parse(version)?;
            print!("{}", formula::write(version, Path::new(folder))?);
            Ok(())
        }
        ["finish", version, folder] => {
            plan::Version::parse(version)?;
            finish(root, version, Path::new(folder))
        }
        ["npm", version, folder] => {
            plan::Version::parse(version)?;
            let folder = Path::new(folder);
            npm::pack(root, version, folder)?;
            npm::check(version, folder)
        }
        _ => Err("unknown release task. Run cargo xtask".into()),
    }
}

fn finish(root: &Path, version: &str, folder: &Path) -> Result<()> {
    for target in TARGETS {
        scan::archive(root, target, version, folder)?;
    }
    let formula = formula::write(version, folder)?;
    scan::text("the formula", &formula)?;
    scan::text("the notes", &fs::read_to_string(folder.join("notes.md"))?)?;
    fs::write(folder.join("putemu.rb"), formula)?;
    println!("The archives, the formula and the notes are fine");
    Ok(())
}

/// Runs a program and returns what it prints.
fn output(program: &str, args: &[&str], folder: &Path) -> Result<String> {
    let output = child(program).args(args).current_dir(folder).output()?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{program} failed: {error}").into());
    }
    Ok(String::from_utf8(output.stdout)?)
}
