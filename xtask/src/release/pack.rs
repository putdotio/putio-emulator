//! Builds the program for one system and packs it with its licenses.

use std::fs;
use std::path::Path;

use super::{Result, TARGETS, licenses, output, scan};
use crate::putemu::{child, target as target_folder};

pub const PROGRAM: &str = "putemu";
pub const LICENSE: &str = "LICENSE";
pub const LIBRARIES: &str = "LIBRARY-LICENSES.txt";
pub const RUST: &str = "RUST-LICENSES.html";

pub fn build(root: &Path, version: &str, folder: &Path, system: &str) -> Result<()> {
    let target = TARGETS
        .into_iter()
        .find(|target| target.name == system)
        .ok_or_else(|| format!("no release for {system}"))?;
    output("rustup", &["target", "add", target.triple], root)?;
    let home = std::env::var("HOME")?;
    let cargo = std::env::var("CARGO_HOME").unwrap_or(format!("{home}/.cargo"));
    let rustup = std::env::var("RUSTUP_HOME").unwrap_or(format!("{home}/.rustup"));
    let root_name = root.to_str().ok_or("the checkout has a strange name")?;
    // The last rule that fits wins.
    let flags = [
        (home.as_str(), "home"),
        (rustup.as_str(), "rustup"),
        (cargo.as_str(), "cargo"),
        (root_name, "putemu"),
    ]
    .map(|(from, to)| format!("--remap-path-prefix={from}={to}"))
    .join("\x1f");
    let status = child(env!("CARGO"))
        .args(["build", "--release", "--locked", "--package", PROGRAM])
        .args(["--target", target.triple])
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        .env("PUTEMU_VERSION", version)
        // Links the x64 program on an arm64 machine too.
        .env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER", "rust-lld")
        .current_dir(root)
        .status()?;
    if !status.success() {
        return Err("cannot build putemu".into());
    }

    let name = target.folder(version);
    let content = folder.join(&name);
    fs::create_dir_all(&content)?;
    let program = target_folder(root)
        .join(target.triple)
        .join("release")
        .join(PROGRAM);
    fs::copy(program, content.join(PROGRAM))?;
    fs::copy(root.join("crates/putemu/LICENSE"), content.join(LICENSE))?;
    fs::write(content.join(LIBRARIES), licenses::libraries(root, target)?)?;
    fs::write(content.join(RUST), licenses::rust(root)?)?;
    let host = output("hostname", &[], root)?;
    let host = host.trim().split('.').next().unwrap_or_default();
    let runner = std::env::var("RUNNER_NAME").unwrap_or_default();
    let traces = [home.as_str(), &rustup, &cargo, root_name, host, &runner].map(str::to_owned);
    for entry in fs::read_dir(&content)? {
        let path = entry?.path();
        scan::machine(&path.display().to_string(), &fs::read(&path)?, &traces)?;
    }
    pack(folder, &name)?;
    fs::remove_dir_all(content)?;
    println!("{}", folder.join(format!("{name}.tar.gz")).display());
    Ok(())
}

/// Packs a folder without the name of the user who built it.
pub fn pack(folder: &Path, name: &str) -> Result<()> {
    let owner: &[&str] = if cfg!(target_os = "macos") {
        &[
            "--no-xattrs",
            "--uid=0",
            "--gid=0",
            "--uname=root",
            "--gname=root",
        ]
    } else {
        &["--owner=root:0", "--group=root:0"]
    };
    let archive = format!("{name}.tar.gz");
    let mut args = owner.to_vec();
    args.extend(["-czf", &archive, name]);
    let status = child("tar")
        .args(args)
        .env("COPYFILE_DISABLE", "1")
        .current_dir(folder)
        .status()?;
    if !status.success() {
        return Err(format!("cannot pack {name}").into());
    }
    Ok(())
}

pub fn sha256(folder: &Path, file: &str) -> Result<String> {
    let line = output("openssl", &["dgst", "-sha256", "-r", file], folder)?;
    let hash = line.split(' ').next().unwrap_or_default();
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("no hash for {file}").into());
    }
    Ok(hash.to_owned())
}
