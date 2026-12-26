//! Packs the archives of a release for npm.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::pack::{LICENSE, PROGRAM};
use super::{LINUX_ARM, LINUX_X64, MAC, Result, TARGETS, Target, output, scan};

const NAME: &str = "@putdotio/emulator";
/// The order of the packages on npm. The last one needs the others.
const FOLDERS: [&str; 4] = ["darwin-arm64", "linux-arm64", "linux-x64", "emulator"];
const BUNDLED: &str = "BUNDLED-LICENSES.txt";

/// Writes one package for each system and one that picks between them. The build of `npm/`
/// has to be there.
pub fn pack(root: &Path, version: &str, folder: &Path) -> Result<()> {
    let packages = folder.join("npm");
    let shared = package_of(root)?;
    for target in TARGETS {
        system(&shared, version, folder, target)?;
    }
    main(root, shared, version, &packages.join("emulator"))?;
    for name in FOLDERS {
        let package = packages.join(name);
        for entry in fs::read_dir(&package)? {
            let path = entry?.path();
            if path.is_file() && path.file_name().is_some_and(|name| name != PROGRAM) {
                scan::bytes(&path.display().to_string(), &fs::read(&path)?)?;
            }
        }
        let made = output(
            "npm",
            &["pack", "--silent", "--pack-destination", ".."],
            &package,
        )?;
        let file = format!("{name}.tgz");
        fs::rename(packages.join(made.trim()), packages.join(&file))?;
        println!("{}", packages.join(file).display());
    }
    Ok(())
}

/// Installs the packages of this system in an empty folder and uses them there.
pub fn check(version: &str, folder: &Path) -> Result<()> {
    let packages = fs::canonicalize(folder.join("npm"))?;
    let target = TARGETS
        .into_iter()
        .find(|target| target.is_native())
        .ok_or("no package for this system")?;
    let empty = packages.join("installed");
    fs::create_dir_all(&empty)?;
    fs::write(empty.join("package.json"), r#"{ "type": "module" }"#)?;
    let file = |name: &str| packages.join(format!("{name}.tgz")).display().to_string();
    let files = [file(system_of(target)), file("emulator")];
    output(
        "npm",
        &["install", "--silent", "--no-audit", &files[0], &files[1]],
        &empty,
    )?;
    let shown = output("npx", &["--no-install", "putemu", "--version"], &empty)?;
    if shown.trim() != format!("putemu {version}") {
        return Err(format!("the installed putemu is {shown}").into());
    }
    let script = "import { startPutemu } from '@putdotio/emulator';
        const putemu = await startPutemu();
        const world = await putemu.openWorld();
        await fetch(world.url + '/v2/files/list?oauth_token=' + world.token);
        console.log((await world.log())[0].status);
        await putemu.stop();";
    fs::write(empty.join("use.js"), script)?;
    if output("node", &["use.js"], &empty)?.trim() != "200" {
        return Err("the installed package does not answer".into());
    }
    fs::remove_dir_all(empty)?;
    println!("The packages of {} work", target.name);
    Ok(())
}

/// The name that Node.js has for a system.
fn system_of(target: Target) -> &'static str {
    match target {
        MAC => FOLDERS[0],
        LINUX_ARM => FOLDERS[1],
        LINUX_X64 => FOLDERS[2],
        _ => unreachable!("every target is above"),
    }
}

fn package_of(root: &Path) -> Result<Map<String, Value>> {
    let text = fs::read_to_string(root.join("npm/package.json"))?;
    Ok(serde_json::from_str(&text)?)
}

fn write(folder: &Path, package: &Map<String, Value>) -> Result<()> {
    let text = serde_json::to_string_pretty(package)?;
    Ok(fs::write(folder.join("package.json"), text + "\n")?)
}

fn system(shared: &Map<String, Value>, version: &str, folder: &Path, target: Target) -> Result<()> {
    let name = system_of(target);
    let (os, cpu) = name.split_once('-').ok_or("a system has two parts")?;
    let package = folder.join("npm").join(name);
    fs::create_dir_all(&package)?;
    let archive = format!("../../{}.tar.gz", target.folder(version));
    output("tar", &["-xzf", &archive, "--strip-components=1"], &package)?;
    let mut content = Map::new();
    for name in [
        "homepage",
        "bugs",
        "license",
        "author",
        "repository",
        "publishConfig",
    ] {
        content.insert(name.to_owned(), shared[name].clone());
    }
    for (key, value) in [
        ("name", json!(format!("{NAME}-{name}"))),
        ("version", json!(version)),
        (
            "description",
            json!(format!("The program of {NAME} for {name}")),
        ),
        ("os", json!([os])),
        ("cpu", json!([cpu])),
        ("preferUnplugged", json!(true)),
    ] {
        content.insert(key.to_owned(), value);
    }
    let readme = format!(
        "# {NAME}-{name}\n\nInstall [{NAME}](https://www.npmjs.com/package/{NAME}). It picks the program for your system.\n"
    );
    fs::write(package.join("README.md"), readme)?;
    write(&package, &content)
}

fn main(root: &Path, mut content: Map<String, Value>, version: &str, package: &Path) -> Result<()> {
    let source = root.join("npm");
    let dist = package.join("dist");
    fs::create_dir_all(&dist)?;
    let build = source.join("dist");
    for entry in fs::read_dir(&build).map_err(|_| "build npm/ first")? {
        let path = entry?.path();
        if path.extension().is_some_and(|end| end != "json") {
            let name = path.file_name().unwrap_or_default();
            scan::bytes(&path.display().to_string(), &fs::read(&path)?)?;
            fs::copy(&path, dist.join(name))?;
        }
    }
    fs::copy(source.join("README.md"), package.join("README.md"))?;
    fs::copy(root.join("LICENSE"), package.join(LICENSE))?;
    fs::write(package.join(BUNDLED), bundled(&source)?)?;
    for only_here in ["devDependencies", "scripts"] {
        content.remove(only_here);
    }
    let systems: Map<_, _> = FOLDERS[..3]
        .iter()
        .map(|name| (format!("{NAME}-{name}"), json!(version)))
        .collect();
    content.insert("version".to_owned(), json!(version));
    content.insert("optionalDependencies".to_owned(), systems.into());
    if let Some(files) = content.get_mut("files").and_then(Value::as_array_mut) {
        files.push(json!(BUNDLED));
    }
    write(package, &content)
}

/// The license of every library inside the built files.
fn bundled(source: &Path) -> Result<String> {
    let built: Value = serde_json::from_str(&fs::read_to_string(source.join("dist/meta.json"))?)?;
    let inputs = built["inputs"]
        .as_object()
        .ok_or("the build has no inputs")?;
    let names: BTreeSet<_> = inputs.keys().filter_map(|path| library(path)).collect();
    let mut all = "The built files contain these libraries.\n".to_owned();
    for name in names {
        let text = fs::read_to_string(source.join("node_modules").join(&name).join(LICENSE))
            .map_err(|_| format!("{name} has no license file"))?;
        all += &format!("\n{}\n\n- {name}\n\n{}\n", "=".repeat(79), text.trim());
    }
    Ok(all)
}

/// The name in a path such as `node_modules/@scope/name/dist/x.js`.
fn library(path: &str) -> Option<String> {
    let (_, path) = path.rsplit_once("node_modules/")?;
    let parts = if path.starts_with('@') { 2 } else { 1 };
    Some(path.split('/').take(parts).collect::<Vec<_>>().join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_library_of_a_built_file() {
        for (path, name) in [
            ("node_modules/effect/dist/Effect.js", Some("effect")),
            ("node_modules/@a/b/c.js", Some("@a/b")),
            ("node_modules/a/node_modules/b/c.js", Some("b")),
            ("src/index.ts", None),
        ] {
            assert_eq!(library(path).as_deref(), name, "{path}");
        }
    }
}
