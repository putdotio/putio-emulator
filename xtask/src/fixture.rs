use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::side::{Result, Side, Token};

const FOLDER: &str = "putemu-fixture";
const UPLOAD: &str = "https://upload.put.io/v2/files/upload";
const BOUNDARY: &str = "putemu-fixture-boundary";

pub const ALLOWED: &[(&str, &str)] = &[
    ("GET", "/v2/files/list"),
    ("GET", "/v2/files/{}/stream"),
    ("GET", "/stream/{}"),
    ("POST", "/v2/files/set-sort-by"),
    ("POST", "/v2/files/create-folder"),
    ("POST", "/v2/files/upload"),
    ("POST", "/v2/files/delete"),
];

/// Files that an earlier version of this command made: the path in the folder
/// and the checksum, or `None` for a folder. The next run deletes them.
const LEFTOVERS: &[(&str, Option<&str>)] = &[];

type Made = (String, Option<String>);

/// Remembers every file below a folder by its path.
pub fn name_files(side: &mut Side, folder: u64) -> Result<()> {
    for (path, file) in tree(side, folder, "")? {
        side.name(file["id"].as_u64().ok_or("file without an id")?, path);
    }
    Ok(())
}

/// Makes one folder on the test account equal to the files in `putemu`.
/// It changes nothing outside that folder.
pub fn copy(from: &Side, to: &mut Side) -> Result<()> {
    let root = folder(to, 0, FOLDER)?;
    to.root = root;
    copy_into(from, to, root)?;
    name_files(to, root)
}

fn copy_into(from: &Side, to: &Side, root: u64) -> Result<()> {
    let mut made = contents(from, 0)?;
    made.extend(
        LEFTOVERS
            .iter()
            .map(|(path, crc32)| ((*path).to_owned(), crc32.map(str::to_owned))),
    );
    let strangers = strangers(&contents(to, root)?, &made);
    if strangers > 0 {
        return Err(format!(
            "{FOLDER} on the test account holds {strangers} files that this command did not make. \
             Move them away first. Nothing was changed"
        )
        .into());
    }
    copy_folder(from, to, 0, root)
}

/// Counts what this command did not make. A second file with one path counts too.
fn strangers(found: &[Made], made: &[Made]) -> usize {
    let mut paths = BTreeSet::new();
    found
        .iter()
        .filter(|file| !made.contains(file) || !paths.insert(&file.0))
        .count()
}

fn contents(side: &Side, folder: u64) -> Result<Vec<Made>> {
    let files = tree(side, folder, "")?;
    Ok(files
        .into_iter()
        .map(|(path, file)| {
            let crc32 = (file["file_type"] != "FOLDER")
                .then(|| file["crc32"].as_str().unwrap_or_default().to_owned());
            (path, crc32)
        })
        .collect())
}

fn tree(side: &Side, folder: u64, path: &str) -> Result<Vec<(String, Value)>> {
    let mut files = Vec::new();
    for file in children(side, folder)? {
        let name = file["name"].as_str().ok_or("file without a name")?;
        let id = file["id"].as_u64().ok_or("file without an id")?;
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

fn copy_folder(from: &Side, to: &Side, source: u64, target: u64) -> Result<()> {
    let form = format!("file_id={target}&sort_by=NAME_ASC");
    to.post("/v2/files/set-sort-by", &form)?.json()?;
    let wanted = children(from, source)?;
    let mut present: BTreeMap<_, _> = children(to, target)?
        .into_iter()
        .filter_map(|file| Some((file["name"].as_str()?.to_owned(), file)))
        .collect();
    for file in wanted {
        let name = file["name"].as_str().ok_or("file without a name")?;
        let id = file["id"].as_u64().ok_or("file without an id")?;
        let old = present.remove(name);
        if file["file_type"] == "FOLDER" {
            copy_folder(from, to, id, folder(to, target, name)?)?;
        } else if old.as_ref().is_none_or(|old| old["crc32"] != file["crc32"]) {
            if let Some(old) = old {
                delete(to, &old)?;
            }
            let content = from.get(&format!("/v2/files/{id}/stream"))?;
            let link = content
                .headers
                .get("location")
                .ok_or("stream did not redirect")?;
            let content = from.send("GET", link, Token::None, &[], None)?;
            upload(to, target, name, &content.bytes)?;
        }
    }
    present.values().try_for_each(|file| delete(to, file))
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
    let folder = match found {
        Some(folder) => folder,
        None => {
            let form = format!("name={}&parent_id={parent}", name.replace(' ', "+"));
            side.post("/v2/files/create-folder", &form)?.json()?["file"].take()
        }
    };
    folder["id"]
        .as_u64()
        .ok_or_else(|| "folder without an id".into())
}

fn delete(side: &Side, file: &Value) -> Result<()> {
    let id = file["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or("file without an id")?;
    side.post(
        "/v2/files/delete?skip_trash=true",
        &format!("file_ids={id}"),
    )?
    .json()?;
    Ok(())
}

fn upload(side: &Side, folder: u64, name: &str, content: &[u8]) -> Result<()> {
    let mut body = Vec::new();
    for (field, value) in [
        ("parent_id", folder.to_string()),
        ("filename", name.to_owned()),
    ] {
        body.extend(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            )
            .bytes(),
        );
    }
    body.extend(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .bytes(),
    );
    body.extend(content);
    body.extend(format!("\r\n--{BOUNDARY}--\r\n").bytes());
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    side.send(
        "POST",
        UPLOAD,
        Token::Account,
        &[],
        Some((&content_type, &body)),
    )?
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
        ] {
            assert_eq!(strangers(&made(&[stranger]), &known), 1, "{stranger:?}");
        }
        let twice = made(&[("Films", None), ("Films", None)]);
        assert_eq!(strangers(&twice, &known), 1);
    }

    #[test]
    fn stops_before_it_changes_a_folder_with_other_files() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let side = Side::new(&putemu.base, &putemu.token).unwrap();
        let shows = children(&side, 0).unwrap()[1]["id"].as_u64().unwrap();
        let error = copy_into(&side, &side, shows).unwrap_err().to_string();
        assert!(error.contains("holds 3 files"), "{error}");
        for entry in putemu.run("log").unwrap() {
            assert_eq!(entry["method"], "GET", "{entry}");
        }
    }
}
