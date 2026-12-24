use std::error::Error;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::Value;

/// Only the comparison itself may read this variable.
pub const LIVE_TOKEN: &str = "PUTIO_TEST_TOKEN";

/// A `putemu` that stops when this value goes away.
pub struct Putemu {
    child: Child,
    binary: PathBuf,
    cache: PathBuf,
    pub base: String,
    pub token: String,
}

impl Putemu {
    pub fn start(root: &Path) -> Result<Self, Box<dyn Error>> {
        if !build(root).status()?.success() {
            return Err("cannot build putemu".into());
        }
        let folder =
            std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), PathBuf::from);
        let binary = folder
            .join("debug")
            .join(format!("putemu{}", std::env::consts::EXE_SUFFIX));
        let cache = folder.join("tmp");
        let mut child = command(&binary, &cache, "0", "start")
            .stdout(Stdio::piped())
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().ok_or("no output")?).lines();
        let started: Value = serde_json::from_str(&lines.next().ok_or("putemu did not start")??)?;
        std::thread::spawn(move || lines.for_each(drop));
        let text = |name: &str| {
            started[name]
                .as_str()
                .map(str::to_owned)
                .ok_or("bad first line")
        };
        Ok(Self {
            child,
            binary,
            cache,
            base: text("url")?,
            token: text("token")?,
        })
    }

    pub fn run(&self, name: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let port = self.base.rsplit(':').next().ok_or("no port")?;
        let output = command(&self.binary, &self.cache, port, name)
            .stderr(Stdio::inherit())
            .output()?;
        if !output.status.success() {
            return Err(format!("putemu {name} failed").into());
        }
        let text = String::from_utf8(output.stdout)?;
        Ok(text
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?)
    }
}

fn build(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO"));
    command
        .args(["build", "--quiet", "--locked", "--package", "putemu"])
        .current_dir(root)
        .env_remove(LIVE_TOKEN);
    command
}

fn command(binary: &Path, cache: &Path, port: &str, name: &str) -> Command {
    let mut command = Command::new(binary);
    command
        .args(["--json", "--port", port, name])
        .env("XDG_CACHE_HOME", cache)
        .env_remove(LIVE_TOKEN);
    command
}

impl Drop for Putemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_child_process_gets_the_live_token() {
        let path = Path::new("putemu");
        for command in [build(path), command(path, path, "0", "start")] {
            let removed = command
                .get_envs()
                .any(|(name, value)| name == LIVE_TOKEN && value.is_none());
            assert!(removed, "{command:?}");
        }
    }
}
