//! Writes the Homebrew formula.

use std::path::Path;

use super::pack::sha256;
use super::{LINUX_ARM, LINUX_X64, MAC, Result, Target};

const TEMPLATE: &str = include_str!("putemu.rb");
const RELEASES: &str = "https://github.com/putdotio/homebrew-tap/releases/download";

pub fn write(version: &str, folder: &Path) -> Result<String> {
    // Homebrew reads the 64 of arm64 as the version of the archive.
    let mut formula = TEMPLATE.replace("<version>", version);
    for target in [MAC, LINUX_ARM, LINUX_X64] {
        let hash = sha256(folder, &format!("{}.tar.gz", target.folder(version)))?;
        formula = fill(&formula, target, version, &hash)?;
    }
    Ok(formula)
}

fn fill(formula: &str, target: Target, version: &str, hash: &str) -> Result<String> {
    let url = format!(
        "{RELEASES}/putemu-v{version}/{}.tar.gz",
        target.folder(version)
    );
    let (url_place, hash_place) = (
        format!("<url {}>", target.name),
        format!("<sha256 {}>", target.name),
    );
    if !formula.contains(&url_place) || !formula.contains(&hash_place) {
        return Err(format!("the formula has no place for {}", target.name).into());
    }
    Ok(formula.replace(&url_place, &url).replace(&hash_place, hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_system_gets_its_own_archive() {
        let mut formula = TEMPLATE.to_owned();
        for (target, hash) in [(MAC, "a"), (LINUX_ARM, "b"), (LINUX_X64, "c")] {
            formula = fill(&formula, target, "1.2.3", hash).unwrap();
            let url = format!(
                "url \"{RELEASES}/putemu-v1.2.3/putemu-1.2.3-{}.tar.gz\"\n",
                target.name
            );
            let after = formula.split_once(&url).unwrap().1;
            let next = after.lines().find(|line| line.contains("sha256")).unwrap();
            assert_eq!(next.trim(), format!("sha256 \"{hash}\""));
        }
        assert!(fill(&formula, MAC, "1.2.3", "a").is_err());
    }
}
