use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::guard::{Allowed, Effect, Place};
use crate::side::{Body, Result, Side, Token};

pub const FOLDER: &str = "putemu-fixture";
pub const CREATE_FOLDER: &str = "/v2/files/create-folder";
const UPLOAD: &str = "https://upload.put.io/v2/files/upload";

pub const SCRATCH: &str = "Scratch";

/// What the copy sends, apart from the requests of the areas.
pub const ALLOWED: &[Allowed] = &[
    (
        "POST",
        "/v2/files/set-sort-by",
        Effect::Changes(&[Place::Into("file_id")]),
    ),
    (
        "POST",
        CREATE_FOLDER,
        Effect::Changes(&[Place::Into("parent_id")]),
    ),
    (
        "POST",
        "/v2/files/upload",
        Effect::Changes(&[Place::Into("parent_id")]),
    ),
    (
        "POST",
        "/v2/files/delete",
        Effect::Changes(&[Place::Below("file_ids")]),
    ),
];

/// Files that an earlier version of this command made: the path in the folder
/// and the checksum, or `None` for a folder. The next run deletes them.
const LEFTOVERS: &[Leftover] = &[];

type Leftover = (&'static str, Option<&'static str>);

type Made = (String, Option<String>);

/// The one change outside the folder: it makes the folder itself.
pub fn first_folder() -> String {
    format!("name={FOLDER}&parent_id=0")
}

/// Remembers every file below a folder by its path.
pub fn name_files(side: &mut Side, folder: u64) -> Result<()> {
    side.root = Some(folder);
    for (path, file) in tree(side, folder, "")? {
        side.name(id(&file)?, &path);
    }
    Ok(())
}

/// Makes one folder on the test account equal to the files in `putemu`.
/// It changes nothing outside that folder.
pub fn copy(from: &Side, to: &mut Side) -> Result<()> {
    let root = folder(to, 0, FOLDER)?;
    to.root = Some(root);
    copy_into(from, to, root, LEFTOVERS)?;
    name_files(to, root)
}

fn copy_into(from: &Side, to: &Side, root: u64, leftovers: &[Leftover]) -> Result<()> {
    let checked = check(from, to, root, leftovers)?;
    copy_folder(from, to, 0, root, &checked)
}

/// Returns the files that the copy may change or delete.
fn check(from: &Side, to: &Side, root: u64, leftovers: &[Leftover]) -> Result<BTreeSet<u64>> {
    let mut made = contents(&tree(from, 0, "")?);
    made.extend(
        leftovers
            .iter()
            .map(|(path, crc32)| ((*path).to_owned(), crc32.map(str::to_owned))),
    );
    let found = tree(to, root, "")?;
    let strangers = strangers(&contents(&found), &made);
    if strangers > 0 {
        return Err(format!(
            "{FOLDER} on the test account holds {strangers} files that this command did not make. \
             Move them away first. Nothing was changed"
        )
        .into());
    }
    found.iter().map(|(_, file)| id(file)).collect()
}

/// Counts what this command did not make. A second file with one path counts too.
fn strangers(found: &[Made], made: &[Made]) -> usize {
    let mut paths = BTreeSet::new();
    let known = |file: &Made| made.contains(file) || is_scratch(file, made);
    found
        .iter()
        .filter(|file| !known(file) || !paths.insert(&file.0))
        .count()
}

/// The questions make folders in `SCRATCH` and move sample files there. A run
/// that stopped early leaves them.
fn is_scratch((path, crc32): &Made, made: &[Made]) -> bool {
    let inside = path
        .strip_prefix(SCRATCH)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    inside && (crc32.is_none() || made.iter().any(|(_, known)| known == crc32))
}

fn contents(files: &[(String, Value)]) -> Vec<Made> {
    files
        .iter()
        .map(|(path, file)| {
            let crc32 = (file["file_type"] != "FOLDER")
                .then(|| file["crc32"].as_str().unwrap_or_default().to_owned());
            (path.clone(), crc32)
        })
        .collect()
}

pub fn id(file: &Value) -> Result<u64> {
    let id = file["id"].as_u64().filter(|id| *id > 0);
    id.ok_or_else(|| "file without an id".into())
}

fn tree(side: &Side, folder: u64, path: &str) -> Result<Vec<(String, Value)>> {
    let mut files = Vec::new();
    for file in children(side, folder)? {
        let name = file["name"].as_str().ok_or("file without a name")?;
        let id = id(&file)?;
        let path = format!("{path}{name}");
        let below = if file["file_type"] == "FOLDER" {
            tree(side, id, &format!("{path}/"))?
        } else {
            Vec::new()
        };
        files.push((path, file));
        files.extend(below);
    }
    Ok(files)
}

fn copy_folder(
    from: &Side,
    to: &Side,
    source: u64,
    target: u64,
    checked: &BTreeSet<u64>,
) -> Result<()> {
    let mut present = BTreeMap::new();
    for file in children(to, target)? {
        only_checked(&file, checked)?;
        let name = file["name"].as_str().ok_or("file without a name")?;
        present.insert(name.to_owned(), file);
    }
    let form = format!("file_id={target}&sort_by=NAME_ASC");
    to.post("/v2/files/set-sort-by", &form)?.json()?;
    for file in children(from, source)? {
        let name = file["name"].as_str().ok_or("file without a name")?;
        let source = id(&file)?;
        let old = present.remove(name);
        if file["file_type"] == "FOLDER" {
            let target = match old {
                Some(old) => id(&old)?,
                None => create_folder(to, target, name)?,
            };
            copy_folder(from, to, source, target, checked)?;
        } else if old.as_ref().is_none_or(|old| old["crc32"] != file["crc32"]) {
            if let Some(old) = old {
                delete(to, &old, checked)?;
            }
            let content = from.get(&format!("/v2/files/{source}/stream"))?;
            let link = content
                .headers
                .get("location")
                .ok_or("stream did not redirect")?;
            let content = from.send("GET", link, Token::None, &[], Body::None)?;
            upload(to, target, name, &content.bytes)?;
        }
    }
    present
        .values()
        .try_for_each(|file| delete(to, file, checked))
}

/// A file can appear after the check. The copy must not touch it.
fn only_checked(file: &Value, checked: &BTreeSet<u64>) -> Result<()> {
    if checked.contains(&id(file)?) {
        Ok(())
    } else {
        Err(format!("a new file appeared in {FOLDER}. The copy stopped").into())
    }
}

fn children(side: &Side, folder: u64) -> Result<Vec<Value>> {
    let mut list = side.json(&format!("/v2/files/list?parent_id={folder}&per_page=1000"))?;
    if !list["cursor"].is_null() {
        return Err("the folder has more than one page".into());
    }
    match list["files"].take() {
        Value::Array(files) => Ok(files),
        _ => Err("no file list".into()),
    }
}

fn folder(side: &Side, parent: u64, name: &str) -> Result<u64> {
    let found = children(side, parent)?
        .into_iter()
        .find(|file| file["name"] == name && file["file_type"] == "FOLDER");
    match found {
        Some(folder) => id(&folder),
        None => create_folder(side, parent, name),
    }
}

fn create_folder(side: &Side, parent: u64, name: &str) -> Result<u64> {
    let form = format!("name={}&parent_id={parent}", name.replace(' ', "+"));
    let reply = side.post(CREATE_FOLDER, &form)?.json()?;
    id(&reply["file"])
}

fn delete(side: &Side, file: &Value, checked: &BTreeSet<u64>) -> Result<()> {
    only_checked(file, checked)?;
    let id = id(file)?;
    if file["file_type"] == "FOLDER" {
        for (_, below) in tree(side, id, "")? {
            only_checked(&below, checked)?;
        }
    }
    side.post(
        "/v2/files/delete?skip_trash=true",
        &format!("file_ids={id}"),
    )?
    .json()?;
    Ok(())
}

fn upload(side: &Side, parent: u64, name: &str, content: &[u8]) -> Result<()> {
    let body = Body::Upload {
        parent,
        name,
        content,
    };
    side.send("POST", UPLOAD, Token::Account, &[], body)?
        .json()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::putemu::Putemu;

    fn made(files: &[(&str, Option<&str>)]) -> Vec<Made> {
        files
            .iter()
            .map(|(path, crc32)| ((*path).to_owned(), crc32.map(str::to_owned)))
            .collect()
    }

    #[test]
    fn knows_its_own_files_by_path_and_content() {
        let known = made(&[("Films", None), ("Films/a.mp4", Some("0a"))]);
        assert_eq!(strangers(&known, &known), 0);
        for stranger in [
            ("Films/b.mp4", Some("0a")),
            ("Films/a.mp4", Some("0b")),
            ("Films/a.mp4", None),
            ("a.mp4", Some("0a")),
            ("Scratch/a.mp4", Some("0b")),
            ("Scratches", None),
        ] {
            assert_eq!(strangers(&made(&[stranger]), &known), 1, "{stranger:?}");
        }
        for scratch in [
            ("Scratch", None),
            ("Scratch/new", None),
            ("Scratch/new/a.mp4", Some("0a")),
        ] {
            assert_eq!(strangers(&made(&[scratch]), &known), 0, "{scratch:?}");
        }
        let twice = made(&[("Films", None), ("Films", None)]);
        assert_eq!(strangers(&twice, &known), 1);
    }

    #[test]
    fn stops_before_it_changes_a_folder_with_other_files() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let side = Side::new(&putemu.base, &putemu.token).unwrap();
        let shows = children(&side, 0).unwrap()[1]["id"].as_u64().unwrap();
        let error = copy_into(&side, &side, shows, &[]).unwrap_err().to_string();
        assert!(error.contains("holds 3 files"), "{error}");
        for entry in putemu.run("log").unwrap() {
            assert_eq!(entry["method"], "GET", "{entry}");
        }
    }

    #[test]
    fn knows_the_files_of_an_earlier_version() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let side = Side::new(&putemu.base, &putemu.token).unwrap();
        let shows = children(&side, 0).unwrap()[1]["id"].as_u64().unwrap();
        let clip = tree(&side, shows, "").unwrap()[1].1["crc32"].clone();
        let clip: &str = clip.as_str().unwrap().to_owned().leak();
        let leftovers = [
            ("Low Tide", None),
            ("Low Tide/Low Tide – Episode 1.mp4", Some(clip)),
            ("Low Tide/Low Tide – Episode 2.mp4", Some(clip)),
        ];
        assert_eq!(check(&side, &side, shows, &leftovers).unwrap().len(), 3);
        for missing in 0..leftovers.len() {
            let mut fewer = leftovers.to_vec();
            fewer.remove(missing);
            let error = check(&side, &side, shows, &fewer).unwrap_err();
            assert!(error.to_string().contains("holds 1 files"), "{error}");
        }
    }

    #[test]
    fn leaves_a_file_alone_that_appears_after_the_check() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let side = Side::new(&putemu.base, &putemu.token).unwrap();
        let checked = check(&side, &side, 0, &[]).unwrap();
        let (_, late) = tree(&side, 0, "").unwrap().pop().unwrap();
        let mut fewer = checked.clone();
        fewer.remove(&id(&late).unwrap());

        let folder = late["parent_id"].as_u64().unwrap();
        let shows = tree(&side, 0, "")
            .unwrap()
            .into_iter()
            .find(|(path, _)| path == "Shows")
            .unwrap()
            .1;
        for error in [
            copy_folder(&side, &side, folder, folder, &fewer).unwrap_err(),
            delete(&side, &late, &fewer).unwrap_err(),
            delete(&side, &shows, &fewer).unwrap_err(),
        ] {
            assert!(error.to_string().contains("new file appeared"), "{error}");
        }
        for entry in putemu.run("log").unwrap() {
            assert_eq!(entry["method"], "GET", "{entry}");
        }
    }
}
