use std::error::Error;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::Value;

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
        let build = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "--locked", "--package", "putemu"])
            .current_dir(root)
            .status()?;
        if !build.success() {
            return Err("cannot build putemu".into());
        }
        let folder =
            std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), PathBuf::from);
        let binary = folder
            .join("debug")
            .join(format!("putemu{}", std::env::consts::EXE_SUFFIX));
        let cache = folder.join("tmp");
        let mut child = Command::new(&binary)
            .args(["--json", "--port", "0", "start"])
            .env("XDG_CACHE_HOME", &cache)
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

    pub fn run(&self, command: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let port = self.base.rsplit(':').next().ok_or("no port")?;
        let output = Command::new(&self.binary)
            .args(["--json", "--port", port, command])
            .env("XDG_CACHE_HOME", &self.cache)
            .stderr(Stdio::inherit())
            .output()?;
        if !output.status.success() {
            return Err(format!("putemu {command} failed").into());
        }
        let text = String::from_utf8(output.stdout)?;
        Ok(text
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?)
    }
}

impl Drop for Putemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
