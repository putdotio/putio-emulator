use std::collections::BTreeMap;

use serde_json::Value;

use crate::side::{Result, Side, Token};

const FOLDER: &str = "putemu-fixture";
const UPLOAD: &str = "https://upload.put.io/v2/files/upload";
const BOUNDARY: &str = "putemu-fixture-boundary";

/// Remembers every file below a folder by its path.
pub fn name_files(side: &mut Side, folder: u64, path: &str) -> Result<()> {
    for file in children(side, folder)? {
        let name = file["name"].as_str().ok_or("file without a name")?;
        let id = file["id"].as_u64().ok_or("file without an id")?;
        side.name(id, format!("{path}{name}"));
        if file["file_type"] == "FOLDER" {
            name_files(side, id, &format!("{path}{name}/"))?;
        }
    }
    Ok(())
}

/// Makes one folder on the test account equal to the files in `putemu`.
/// It changes nothing outside that folder.
pub fn copy(from: &Side, to: &mut Side) -> Result<()> {
    let root = folder(to, 0, FOLDER)?;
    to.root = root;
    copy_folder(from, to, 0, root)?;
    name_files(to, root, "")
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
