//! Collects the license texts of everything inside a program.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{Result, Target, output};

/// The Linux programs also contain the C library and the unwinder of Rust.
const LINUX: [(&str, &str); 2] = [
    ("musl", include_str!("licenses/musl.txt")),
    ("LLVM libunwind", include_str!("licenses/libunwind.txt")),
];
const STARTS: [&str; 5] = ["LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT"];

pub fn libraries(root: &Path, target: Target) -> Result<String> {
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, folder) in crates(root, target)? {
        let mut found = false;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let file = entry.file_name().to_string_lossy().to_uppercase();
            if STARTS.iter().any(|start| file.starts_with(start)) && entry.path().is_file() {
                let text = fs::read_to_string(entry.path())?.replace("\r\n", "\n");
                texts.entry(text).or_default().insert(name.clone());
                found = true;
            }
        }
        if !found {
            return Err(format!("{name} has no license file").into());
        }
    }
    if target.is_linux() {
        for (name, text) in LINUX {
            texts
                .entry(text.to_owned())
                .or_default()
                .insert(name.to_owned());
        }
    }
    let mut all = "putemu contains these libraries. The licenses of the Rust standard library\n\
        are in RUST-LICENSES.html.\n"
        .to_owned();
    for (text, names) in texts {
        all += &format!("\n{}\n\n", "=".repeat(79));
        for name in names {
            all += &format!("- {name}\n");
        }
        all += &format!("\n{}\n", text.trim_matches('\n'));
    }
    Ok(all)
}

pub fn rust(root: &Path) -> Result<Vec<u8>> {
    let folder = output("rustc", &["--print", "sysroot"], root)?;
    let file = Path::new(folder.trim()).join("share/doc/rust/COPYRIGHT-library.html");
    Ok(fs::read(file)?)
}

/// Every library that the program for this system links, with its folder.
fn crates(root: &Path, target: Target) -> Result<Vec<(String, String)>> {
    let metadata = output(
        env!("CARGO"),
        &[
            "metadata",
            "--format-version=1",
            "--locked",
            "--filter-platform",
            target.triple,
        ],
        root,
    )?;
    let metadata: Value = serde_json::from_str(&metadata)?;
    let by_id = |list: &Value| -> HashMap<String, Value> {
        let list = list.as_array().map_or(&[][..], Vec::as_slice);
        list.iter()
            .map(|item| {
                (
                    item["id"].as_str().unwrap_or_default().to_owned(),
                    item.clone(),
                )
            })
            .collect()
    };
    let packages = by_id(&metadata["packages"]);
    let nodes = by_id(&metadata["resolve"]["nodes"]);
    let program = packages
        .iter()
        .find(|(_, package)| package["name"] == "putemu")
        .ok_or("cargo does not know putemu")?;
    let mut seen = HashSet::from([program.0.clone()]);
    let mut open = vec![program.0.clone()];
    let mut found = Vec::new();
    while let Some(id) = open.pop() {
        for dependency in nodes[&id]["deps"].as_array().ok_or("no dependencies")? {
            let kinds = dependency["dep_kinds"].as_array().ok_or("no kinds")?;
            let id = dependency["pkg"].as_str().ok_or("no package")?.to_owned();
            if kinds.iter().any(|kind| kind["kind"].is_null()) && seen.insert(id.clone()) {
                let text = |name: &str| packages[&id][name].as_str().unwrap_or_default();
                let folder = Path::new(text("manifest_path"))
                    .parent()
                    .ok_or("no folder")?;
                found.push((
                    format!("{} {}", text("name"), text("version")),
                    folder.to_string_lossy().into_owned(),
                ));
                open.push(id);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::super::{LINUX_X64, MAC};
    use super::*;

    #[test]
    fn names_each_library_inside_the_program_and_no_test_library() {
        let linux = libraries(crate::root(), LINUX_X64).unwrap();
        let mac = libraries(crate::root(), MAC).unwrap();
        for name in ["- axum ", "- clap ", "- tokio ", "- serde_json "] {
            assert!(linux.contains(name) && mac.contains(name), "{name}");
        }
        for name in ["- tear", "- ureq ", "- putemu", "- xtask"] {
            assert!(!linux.contains(name) && !mac.contains(name), "{name}");
        }
        assert!(linux.contains("- musl\n") && !mac.contains("- musl\n"));
    }
}
