use std::error::Error;
use std::ffi::OsStr;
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
    pub base: String,
    pub token: String,
}

impl Putemu {
    pub fn start(root: &Path) -> Result<Self, Box<dyn Error>> {
        if !build(root).status()?.success() {
            return Err("cannot build putemu".into());
        }
        let binary = target(root)
            .join("debug")
            .join(format!("putemu{}", std::env::consts::EXE_SUFFIX));
        let mut child = command(&binary, "0", "start")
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
            base: text("url")?,
            token: text("token")?,
        })
    }

    /// The folder with the `putemu` program.
    pub fn folder(&self) -> &Path {
        self.binary.parent().unwrap_or(Path::new("."))
    }

    pub fn run(&self, name: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let port = self.base.rsplit(':').next().ok_or("no port")?;
        let output = command(&self.binary, port, name)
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

pub fn target(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), PathBuf::from)
}

/// The requests and options in the log that `putemu` does not know.
pub fn unknown(log: &[Value]) -> Vec<String> {
    log.iter()
        .filter(|entry| entry["unknown"] != false)
        .map(|entry| {
            format!(
                "{} {} has a part that putemu does not know {}",
                entry["method"], entry["path"], entry["unknown_options"]
            )
        })
        .collect()
}

/// Starts every other program, so none of them gets the live token.
#[allow(clippy::disallowed_methods, reason = "this is the one place")]
pub fn child(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.env_remove(LIVE_TOKEN);
    command
}

fn build(root: &Path) -> Command {
    let mut command = child(env!("CARGO"));
    command
        .args(["build", "--quiet", "--locked", "--package", "putemu"])
        .current_dir(root);
    command
}

fn command(binary: &Path, port: &str, name: &str) -> Command {
    let mut command = child(binary);
    command.args(["--json", "--port", port, name]);
    command
}

fn stop(process: u32) -> Command {
    let mut command = child("kill");
    command.arg(process.to_string());
    command
}

impl Drop for Putemu {
    /// Asks it to stop first, so it can remove the file with its address.
    fn drop(&mut self) {
        let asked = stop(self.child.id())
            .status()
            .is_ok_and(|status| status.success());
        if !asked {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_child_process_gets_the_live_token() {
        let path = Path::new("putemu");
        for command in [build(path), command(path, "0", "start"), stop(1)] {
            let removed = command
                .get_envs()
                .any(|(name, value)| name == LIVE_TOKEN && value.is_none());
            assert!(removed, "{command:?}");
        }
    }
}
