use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::time::Duration;

use serde_json::{Map, Value, json};
use ureq::http::{Request, Uri};
use ureq::{Agent, SendBody};

use crate::area::AREAS;
use crate::fixture;
use crate::guard::{self, Allowed, Effect, Place};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

const ORIGIN: &str = "http://127.0.0.1:4330";
const MAX_BODY: u64 = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 20;
const BOUNDARY: &str = "putemu-fixture-boundary";
const HEADERS: [&str; 12] = [
    "access-control-allow-credentials",
    "access-control-allow-origin",
    "access-control-expose-headers",
    "cache-control",
    "content-disposition",
    "content-range",
    "content-type",
    "location",
    "accept-ranges",
    "tus-resumable",
    "upload-length",
    "upload-offset",
];

/// One put.io: the live one or `putemu`. Both answer the same questions.
pub struct Side {
    agent: Agent,
    base: String,
    token: String,
    pub download_token: String,
    username: String,
    names: RefCell<BTreeMap<u64, String>>,
    /// The folder that stands for the root folder on the live side. Without it
    /// this side refuses every change.
    pub root: Option<u64>,
    /// Files below that folder that this side put in the trash.
    trashed: RefCell<BTreeSet<u64>>,
    /// Files below that folder that this side deleted for good.
    gone: RefCell<BTreeSet<u64>>,
    /// The addresses of the `tus` uploads that this side began.
    begun: RefCell<BTreeSet<String>>,
}

pub enum Body<'a> {
    None,
    Form(&'a str),
    Upload {
        parent: u64,
        name: &'a str,
        content: &'a [u8],
    },
    /// Begins a `tus` upload.
    Begin {
        parent: u64,
        name: &'a str,
        length: usize,
    },
    /// The bytes of a `tus` upload from an offset on.
    Rest {
        offset: usize,
        content: &'a [u8],
    },
}

pub struct Answer {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy)]
pub enum Token<'a> {
    Account,
    Download,
    None,
    Is(&'a str),
}

impl Side {
    pub fn new(base: &str, token: &str) -> Result<Self> {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent("putemu-compare")
            .build()
            .into();
        let mut side = Self {
            agent,
            base: base.to_owned(),
            token: token.to_owned(),
            download_token: String::new(),
            username: String::new(),
            names: RefCell::default(),
            root: None,
            trashed: RefCell::default(),
            gone: RefCell::default(),
            begun: RefCell::default(),
        };
        let info = side.json("/v2/account/info?download_token=1")?;
        side.download_token = info["info"]["download_token"]
            .as_str()
            .ok_or("no download token")?
            .to_owned();
        side.username = info["info"]["username"]
            .as_str()
            .ok_or("no username")?
            .to_owned();
        Ok(side)
    }

    /// Gives this `putemu` the sort order of the live account, because new
    /// folders show it. The live side can never do this.
    pub fn sort_like(&self, live: &Self) -> Result<()> {
        let uri: Uri = self.base.parse()?;
        if uri.host() != Some("127.0.0.1") {
            return Err("only putemu can change its settings".into());
        }
        let settings = live.json("/v2/account/settings")?;
        let sort_by = settings["settings"]["sort_by"]
            .as_str()
            .ok_or("no sort order")?;
        let url = format!("{}/v2/account/settings", self.base);
        let saved = self
            .agent
            .post(url)
            .header("authorization", format!("Bearer {}", self.token))
            .content_type("application/x-www-form-urlencoded")
            .send(format!("sort_by={sort_by}"));
        if saved.is_ok_and(|reply| reply.status() == 200) {
            Ok(())
        } else {
            Err("putemu did not save the sort order".into())
        }
    }

    /// put.io takes uploads on another host.
    pub fn upload_url(&self) -> String {
        let base = self.base.replace("https://api.", "https://upload.");
        base + fixture::UPLOAD
    }

    pub fn tus_url(&self) -> String {
        self.upload_url().replace(fixture::UPLOAD, fixture::TUS)
    }

    pub fn name(&self, id: u64, name: &str) {
        self.names.borrow_mut().insert(id, name.to_owned());
    }

    pub fn id(&self, name: &str) -> Result<u64> {
        self.names
            .borrow()
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(id, _)| *id)
            .ok_or_else(|| format!("there is no {name}").into())
    }

    pub fn send(
        &self,
        method: &str,
        path: &str,
        token: Token<'_>,
        headers: &[(&str, &str)],
        body: Body<'_>,
    ) -> Result<Answer> {
        let mut url = if path.starts_with("http") {
            path.to_owned()
        } else {
            self.base.clone() + path
        };
        let allowed = self.check(method, &url)?;
        let changed = self.guard(allowed, &url, &body)?;
        let for_good = url
            .split(['?', '&'])
            .any(|option| option == "skip_trash=true");
        let token = match token {
            Token::Account => Some(self.token.as_str()),
            Token::Download => Some(self.download_token.as_str()),
            Token::Is(token) => Some(token),
            Token::None => None,
        };
        let is_tus = matches!(allowed.2, Effect::Continues) || matches!(body, Body::Begin { .. });
        // The web app sends the token of an upload in a header.
        if let Some(token) = token.filter(|_| !is_tus) {
            url += if url.contains('?') { "&" } else { "?" };
            url += "oauth_token=";
            url += token;
        }
        let mut request = Request::builder()
            .method(method)
            .uri(url)
            .header("origin", ORIGIN);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let tus = match &body {
            Body::Begin {
                parent,
                name,
                length,
            } => {
                let (name, parent) = (base64(name), base64(&parent.to_string()));
                let metadata = format!(
                    "name {name},parent_id {parent},type {}",
                    base64("video/mp4")
                );
                vec![
                    ("upload-length", length.to_string()),
                    ("upload-metadata", metadata),
                ]
            }
            Body::Rest { offset, .. } => vec![("upload-offset", offset.to_string())],
            _ => Vec::new(),
        };
        if let Some(token) = token.filter(|_| is_tus) {
            request = request
                .header("tus-resumable", "1.0.0")
                .header("authorization", format!("token {token}"));
        }
        let begins = matches!(body, Body::Begin { .. });
        let (content_type, bytes) = match body {
            Body::None => (None, Vec::new()),
            Body::Form(form) => (
                Some("application/x-www-form-urlencoded".to_owned()),
                form.as_bytes().to_vec(),
            ),
            Body::Upload {
                parent,
                name,
                content,
            } => (
                Some(format!("multipart/form-data; boundary={BOUNDARY}")),
                multipart(parent, name, content),
            ),
            Body::Begin { .. } => (None, Vec::new()),
            Body::Rest { content, .. } => (
                Some("application/offset+octet-stream".to_owned()),
                content.to_vec(),
            ),
        };
        for (name, value) in tus {
            request = request.header(name, value);
        }
        let sent = match content_type {
            Some(content_type) => {
                let request = request.header("content-type", content_type);
                let bytes = std::io::Cursor::new(bytes);
                self.agent
                    .run(request.body(SendBody::from_owned_reader(bytes))?)
            }
            None => self.agent.run(request.body(())?),
        };
        // The URL has the token, so the error must not carry it.
        let mut response = sent.map_err(|_| format!("{method} request did not finish"))?;
        let headers: BTreeMap<String, String> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some((
                    name.to_string(),
                    String::from_utf8(value.as_bytes().to_vec()).ok()?,
                ))
            })
            .collect();
        let status = response.status().as_u16();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()?;
        if let Some(address) = headers.get("location").filter(|_| begins && status == 201) {
            self.begun.borrow_mut().insert(address.clone());
        }
        if status == 200 {
            self.remember(allowed.1, for_good, changed);
        }
        Ok(Answer {
            status,
            headers,
            bytes,
        })
    }

    fn check(&self, method: &str, url: &str) -> Result<Allowed> {
        let uri: Uri = url.parse().map_err(|_| "the address is not valid")?;
        let base: Uri = self.base.parse()?;
        let same = uri.scheme() == base.scheme() && uri.authority() == base.authority();
        let live = base.host() == Some("api.put.io")
            && uri.scheme_str() == Some("https")
            && uri.host().is_some_and(|host| host.ends_with(".put.io"));
        if !same && !live {
            return Err(format!("{method} goes to a host that is not put.io").into());
        }
        AREAS
            .iter()
            .flat_map(|area| area.allowed)
            .chain(fixture::ALLOWED)
            .find(|(known, shape, _)| *known == method && fits(shape, uri.path()))
            .copied()
            .ok_or_else(|| {
                let shape = path_shape(uri.path());
                format!("{method} {shape} is not in the list of allowed requests").into()
            })
    }

    /// Refuses to change a file that is not below the folder of the comparison.
    /// Returns the files that the request changes.
    fn guard(&self, allowed: Allowed, url: &str, body: &Body<'_>) -> Result<Vec<u64>> {
        let (method, shape, effect) = allowed;
        let places = match effect {
            Effect::Reads => return Ok(Vec::new()),
            Effect::Continues if self.begun.borrow().contains(url) => return Ok(Vec::new()),
            Effect::Continues => {
                return Err(
                    format!("{method} {shape} was refused: it is not from this run").into(),
                );
            }
            Effect::Changes(places) => places,
        };
        let uri: Uri = url.parse()?;
        let upload;
        let form = match body {
            Body::None => "",
            Body::Form(form) => *form,
            Body::Rest { .. } => return Err("this request does not send bytes".into()),
            Body::Upload { parent, .. } | Body::Begin { parent, .. } => {
                upload = format!("parent_id={parent}");
                &upload
            }
        };
        let paths = (shape, uri.path());
        let files = guard::named(places, paths, uri.query().unwrap_or_default(), form)
            .map_err(|error| format!("{method} {shape} was refused: {error}"))?;
        if shape == fixture::CREATE_FOLDER && self.root.is_none() && form == fixture::first_folder()
        {
            return Ok(Vec::new());
        }
        for (place, id) in &files {
            let own = match place {
                Place::Into(_) if Some(*id) == self.root => true,
                Place::Into(_) | Place::Below(_) => match self.is_below(*id)? {
                    Some(below) => below,
                    None => self.gone.borrow().contains(id),
                },
                Place::Trashed(_) => {
                    self.trashed.borrow().contains(id) || self.gone.borrow().contains(id)
                }
            };
            if !own {
                let folder = fixture::FOLDER;
                return Err(format!(
                    "{method} {shape} was refused: it names a file that is not below {folder}"
                )
                .into());
            }
        }
        Ok(files.into_iter().map(|(_, id)| id).collect())
    }

    /// A restored file is an ordinary file again: the next change asks where it is.
    fn remember(&self, shape: &str, for_good: bool, files: Vec<u64>) {
        let mut trashed = self.trashed.borrow_mut();
        match shape {
            "/v2/files/delete" if for_good => self.gone.borrow_mut().extend(files),
            "/v2/files/delete" => trashed.extend(files),
            "/v2/trash/restore" => trashed.retain(|file| !files.contains(file)),
            "/v2/trash/delete" => {
                trashed.retain(|file| !files.contains(file));
                self.gone.borrow_mut().extend(files);
            }
            _ => {}
        }
    }

    /// Asks the account itself, so no list in this program can be wrong.
    /// `None` when the account does not have the file.
    fn is_below(&self, file: u64) -> Result<Option<bool>> {
        let Some(root) = self.root else {
            return Ok(Some(false));
        };
        let mut next = file;
        for _ in 0..MAX_DEPTH {
            if next == 0 || next == root {
                return Ok(Some(next == root && file != root));
            }
            let path = format!("/v2/files/list?parent_id={next}&per_page=1");
            let answer = self.get(&path)?;
            if answer.status == 404 {
                return Ok((next != file).then_some(false));
            }
            next = answer.json()?["parent"]["parent_id"]
                .as_u64()
                .unwrap_or_default();
        }
        Ok(Some(false))
    }

    pub fn get(&self, path: &str) -> Result<Answer> {
        self.send("GET", path, Token::Account, &[], Body::None)
    }

    pub fn post(&self, path: &str, form: &str) -> Result<Answer> {
        self.send("POST", path, Token::Account, &[], Body::Form(form))
    }

    pub fn json(&self, path: &str) -> Result<Value> {
        self.get(path)?.json()
    }

    /// Replaces everything that must differ between two accounts by its meaning.
    pub fn plain(&self, answer: &Answer) -> Value {
        let mut keys = Vec::new();
        let headers: Map<_, _> = HEADERS
            .iter()
            .filter_map(|name| Some((name, answer.headers.get(*name)?)))
            .map(|(name, value)| ((*name).to_owned(), json!(self.text(value, &mut keys))))
            .collect();
        let content_type = answer
            .headers
            .get("content-type")
            .map_or("", String::as_str);
        let body = if content_type.starts_with("application/json") {
            serde_json::from_slice(&answer.bytes)
                .map_or(json!("not JSON"), |body| self.value("", &body, &mut keys))
        } else if content_type.contains("mpegurl") || content_type.starts_with("text/vtt") {
            String::from_utf8_lossy(&answer.bytes)
                .lines()
                .map(|line| json!(self.text(line, &mut keys)))
                .collect()
        } else if content_type.starts_with("application/xspf") {
            let text = String::from_utf8_lossy(&answer.bytes).replace("&amp;", "&");
            ["title", "location"]
                .map(|tag| {
                    let start = format!("<{tag}>");
                    let parts = text.split(&start).skip(1);
                    let texts = parts.filter_map(|part| part.split_once("</"));
                    let texts: Vec<_> = texts
                        .map(|(text, _)| json!(self.text(text, &mut keys)))
                        .collect();
                    json!(texts)
                })
                .into()
        } else if content_type.starts_with("text/html") || content_type.starts_with("image/") {
            json!("not compared")
        } else if content_type == "video/MP2T" {
            json!({ "first_byte": answer.bytes.first(), "empty": answer.bytes.is_empty() })
        } else {
            json!({ "length": answer.bytes.len(), "crc32": crc32fast::hash(&answer.bytes) })
        };
        json!({ "status": answer.status, "headers": headers, "body": body })
    }

    /// The folder of the comparison, when it is not the root folder itself.
    fn moved_root(&self) -> Option<u64> {
        self.root.filter(|root| *root > 0)
    }

    fn value(&self, name: &str, value: &Value, keys: &mut Vec<String>) -> Value {
        match value {
            Value::Object(object) => object
                .iter()
                .map(|(name, value)| (name.clone(), self.value(name, value, keys)))
                .collect::<Map<_, _>>()
                .into(),
            Value::Array(items) => items
                .iter()
                .filter(|item| self.moved_root().is_none_or(|root| item[0] != root))
                .map(|item| self.value(name, item, keys))
                .collect(),
            Value::Number(number)
                if number.as_u64().is_some() && number.as_u64() == self.moved_root() =>
            {
                json!(0)
            }
            Value::Number(number) => {
                let names = self.names.borrow();
                match number.as_u64().and_then(|id| Some((id, names.get(&id)?))) {
                    Some((id, file)) if id > 0 => json!(format!("<{file}>")),
                    _ => value.clone(),
                }
            }
            Value::String(text) if *text == self.username => json!("<username>"),
            Value::String(text) if matches!(name, "key" | "default" | "cursor") => {
                json!(key(text, keys))
            }
            Value::String(text) => json!(self.text(text, keys)),
            other => other.clone(),
        }
    }

    fn text(&self, text: &str, keys: &mut Vec<String>) -> String {
        // Byte positions depend on the program that cut the video.
        if text.starts_with("#EXT-X-BYTERANGE:") {
            return "#EXT-X-BYTERANGE:<range>".to_owned();
        }
        if text.starts_with("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=") && !text.contains("=<") {
            let rest = text.split_once(',').map_or("", |(_, rest)| rest);
            return self.text(
                &format!("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=<number>,{rest}"),
                keys,
            );
        }
        if let Some(time) = time(text) {
            return time;
        }
        let Some(start) = text.find("http").filter(|start| {
            text[*start..].starts_with("http://") || text[*start..].starts_with("https://")
        }) else {
            return text.to_owned();
        };
        if text.contains("/v2/docs") || text == ORIGIN {
            return text.to_owned();
        }
        let (before, rest) = text.split_at(start);
        let end = rest.find('"').unwrap_or(rest.len());
        let (url, after) = rest.split_at(end);
        format!("{before}{}{after}", self.url(url, keys))
    }

    fn url(&self, url: &str, keys: &mut Vec<String>) -> String {
        const KEYED: [&str; 7] = [
            "playlist",
            "stream-new",
            "stream",
            "subtitles",
            "screenshots",
            "thumbnails",
            "avatars",
        ];
        let (address, query) = url.split_once('?').unwrap_or((url, ""));
        let path = address.splitn(4, '/').nth(3).unwrap_or_default();
        let mut plain = "<put.io>".to_owned();
        let mut previous = "";
        let names = self.names.borrow();
        for part in path.split('/') {
            plain.push('/');
            let named = part.parse().ok().and_then(|id| names.get(&id));
            plain += &match named {
                Some(name) => format!("<{name}>"),
                None if KEYED.contains(&previous) => key(part, keys),
                None => part.to_owned(),
            };
            previous = part;
        }
        for (index, pair) in query.split('&').filter(|pair| !pair.is_empty()).enumerate() {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = match name {
                "oauth_token" if value == self.token => "<account token>",
                "oauth_token" if value == self.download_token => "<download token>",
                "oauth_token" => "<other token>",
                "u" => "<key>",
                _ => value,
            };
            plain += &format!("{}{name}={value}", if index == 0 { '?' } else { '&' });
        }
        plain
    }
}

impl Answer {
    pub fn json(&self) -> Result<Value> {
        if self.status != 200 {
            return Err(format!("status {}", self.status).into());
        }
        Ok(serde_json::from_slice(&self.bytes)?)
    }

    pub fn links(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.bytes)
            .split(['"', '\n'])
            .filter(|part| part.starts_with("http"))
            .map(str::to_owned)
            .collect()
    }
}

fn multipart(parent: u64, name: &str, content: &[u8]) -> Vec<u8> {
    let parent = parent.to_string();
    let mut body = Vec::new();
    for (field, value) in [("parent_id", parent.as_str()), ("filename", name)] {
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
    body
}

fn base64(text: &str) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in text.as_bytes().chunks(3) {
        let bits = (0..3).fold(0, |bits, place| {
            bits << 8 | usize::from(*three.get(place).unwrap_or(&0))
        });
        for place in 0..4 {
            let sign = SIGNS[bits >> (18 - 6 * place) & 63];
            out.push(if place > three.len() {
                '='
            } else {
                sign.into()
            });
        }
    }
    out
}

/// The short words of a path. Any other part can be a key.
pub fn path_shape(path: &str) -> String {
    let plain = |part: &str| {
        part.len() < 16
            && part
                .chars()
                .all(|sign| sign.is_ascii_lowercase() || sign == '-')
    };
    let parts: Vec<_> = path
        .split('/')
        .map(|part| if plain(part) { part } else { "*" })
        .collect();
    parts.join("/")
}

/// Operation IDs are numbers. Other placeholders accept any name.
pub fn fits(shape: &str, path: &str) -> bool {
    shape.split('/').count() == path.split('/').count()
        && shape
            .split('/')
            .zip(path.split('/'))
            .all(|(expected, part)| match expected {
                "{id}" => part.parse::<u64>().is_ok(),
                name if name.starts_with('{') => is_name(part),
                literal => literal == part,
            })
}

/// Refuses parts that a server could read as another path.
fn is_name(part: &str) -> bool {
    let part = part.to_lowercase();
    !matches!(part.as_str(), "" | "." | "..")
        && !["%2e", "%2f", "%5c", "\\"]
            .iter()
            .any(|hidden| part.contains(hidden))
}

/// Numbers keys by first use, so two uses of one key stay equal.
pub fn key(text: &str, keys: &mut Vec<String>) -> String {
    let index = keys
        .iter()
        .position(|known| known == text)
        .unwrap_or_else(|| {
            keys.push(text.to_owned());
            keys.len() - 1
        });
    format!("<key {}>", index + 1)
}

/// The form of a time without the time itself.
fn time(text: &str) -> Option<String> {
    let form: String = text
        .chars()
        .map(|sign| if sign.is_ascii_digit() { '0' } else { sign })
        .collect();
    let is_time = form.starts_with("0000-00-00") && form.len() > 10 && form.contains("00:00:00");
    is_time.then(|| format!("<time {form}>"))
}

#[cfg(test)]
mod tests {
    use std::io::{self, BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;
    use crate::area;
    use crate::putemu::Putemu;

    fn side(base: &str) -> Side {
        Side {
            agent: Agent::new_with_defaults(),
            base: base.to_owned(),
            token: String::new(),
            download_token: String::new(),
            username: String::new(),
            names: RefCell::default(),
            root: None,
            trashed: RefCell::default(),
            gone: RefCell::default(),
            begun: RefCell::default(),
        }
    }

    #[test]
    fn refuses_every_request_that_is_not_in_the_list() {
        let live = side("https://api.put.io");
        for (method, url) in [
            ("GET", "https://api.put.io/v2/files/list?parent_id=1"),
            ("GET", "https://api.put.io/v2/files/1/stream"),
            ("POST", "https://upload.put.io/v2/files/upload"),
        ] {
            assert!(live.check(method, url).is_ok(), "{method} {url}");
        }
        for (method, url) in [
            ("POST", "https://api.put.io/v2/trash/empty"),
            ("POST", "https://api.put.io/v2/events/delete"),
            ("POST", "https://api.put.io/v2/account/settings"),
            ("POST", "https://api.put.io/v2/oauth/clients/delete-all"),
            ("DELETE", "https://api.put.io/v2/files/list"),
            ("POST", "https://api.put.io/v2/files/1/stream"),
            ("GET", "https://api.put.io/v2/files/1/stream/more"),
            ("GET", "https://api.put.io/v2/files//stream"),
            ("GET", "https://api.put.io/v2/files/./stream"),
            ("GET", "https://api.put.io/v2/files/../stream"),
            ("GET", "https://api.put.io/v2/files/%2e%2E/stream"),
            ("GET", "https://api.put.io/v2/files/1%2Fmove/stream"),
            ("GET", "https://api.put.io/v2/files/1%5cmove/stream"),
            ("GET", "http://api.put.io/v2/files/list"),
            ("GET", "https://put.io.example.com/v2/files/list"),
            ("GET", "https://example.com/v2/files/list"),
        ] {
            assert!(live.check(method, url).is_err(), "{method} {url}");
        }
        let ours = side("http://127.0.0.1:7888");
        assert!(ours.check("GET", "http://127.0.0.1:7888/v2/config").is_ok());
        assert!(ours.check("GET", "https://api.put.io/v2/config").is_err());
        let refused = ours.post("/v2/trash/empty", "").err().unwrap().to_string();
        assert!(refused.contains("not in the list"), "{refused}");
    }

    #[test]
    fn changes_only_files_below_its_own_folder() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let mut side = Side::new(&putemu.base, &putemu.token).unwrap();
        fixture::name_files(&mut side, 0).unwrap();
        let (video, shows, episode) = (
            side.id(area::VIDEO).unwrap(),
            side.id("Shows").unwrap(),
            side.id(area::EPISODE).unwrap(),
        );
        let change = |side: &Side, id: u64| {
            let path = format!("/v2/files/{id}/start-from/set");
            side.post(&path, "time=1").map(|answer| answer.status)
        };
        side.root = Some(shows);
        assert_eq!(change(&side, episode).unwrap(), 200);
        let before = putemu.run("log").unwrap().len();

        let into = |id: u64| format!("name=x&parent_id={id}");
        let refused: Vec<Result<Answer>> = vec![
            side.post(&format!("/v2/files/{video}/start-from/set"), "time=1"),
            side.get(&format!("/v2/files/{video}/start-from/delete")),
            side.post("/v2/files/create-folder", &into(0)),
            side.post(
                "/v2/files/create-folder",
                &into(side.id(area::FILMS).unwrap()),
            ),
            side.post("/v2/files/create-folder", "name=x"),
            side.post("/v2/files/create-folder", &fixture::first_folder()),
            side.post("/v2/files/delete", "file_ids=0"),
            side.post("/v2/files/delete", &format!("file_ids={shows}")),
            side.post("/v2/files/delete", &format!("file_ids={episode},{video}")),
            side.post("/v2/files/delete", "file_ids=99999"),
            side.post("/v2/files/set-sort-by", "file_id=0&sort_by=NAME_ASC"),
            side.send(
                "POST",
                "/v2/files/upload",
                Token::Account,
                &[],
                Body::Upload {
                    parent: 0,
                    name: "x",
                    content: b"x",
                },
            ),
            side.send(
                "POST",
                &side.tus_url(),
                Token::Account,
                &[],
                Body::Begin {
                    parent: 0,
                    name: "x",
                    length: 1,
                },
            ),
            side.send(
                "PATCH",
                &(side.tus_url() + "1"),
                Token::Account,
                &[],
                Body::Rest {
                    offset: 0,
                    content: b"x",
                },
            ),
        ];
        for (number, answer) in refused.into_iter().enumerate() {
            let error = answer.err().map(|error| error.to_string());
            assert!(
                error
                    .as_ref()
                    .is_some_and(|error| error.contains("was refused")),
                "{number}: {error:?}"
            );
        }
        for entry in &putemu.run("log").unwrap()[before..] {
            assert_eq!(entry["operation"], "files.list", "{entry}");
        }

        side.root = None;
        assert!(change(&side, episode).is_err());
    }

    #[test]
    fn goes_on_only_with_an_upload_that_began() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let mut side = side(&base);
        side.root = Some(1);
        let address = side.tus_url() + "1";
        for (status, goes_on) in [("200 OK", false), ("201 Created", true)] {
            std::thread::scope(|scope| {
                let answer = |status: &str| {
                    let mut stream = server.accept().unwrap().0;
                    let mut head = BufReader::new(&stream).lines().map_while(io::Result::ok);
                    head.find(String::is_empty).unwrap();
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nLocation: {address}\r\n\
                         Content-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(reply.as_bytes()).unwrap();
                };
                let server = scope.spawn(move || answer(status));
                let begin = Body::Begin {
                    parent: 1,
                    name: "x",
                    length: 1,
                };
                side.send("POST", &side.tus_url(), Token::Account, &[], begin)
                    .unwrap();
                server.join().unwrap();
            });
            assert_eq!(side.begun.borrow().contains(&address), goes_on, "{status}");
        }
    }

    #[test]
    fn asks_again_where_a_restored_file_is() {
        let putemu = Putemu::start(crate::root()).unwrap();
        let mut side = Side::new(&putemu.base, &putemu.token).unwrap();
        let mut other = Side::new(&putemu.base, &putemu.token).unwrap();
        fixture::name_files(&mut side, 0).unwrap();
        other.root = Some(0);
        let (shows, films) = (side.id("Shows").unwrap(), side.id(area::FILMS).unwrap());
        side.root = Some(shows);
        let folder = |name: &str| {
            let form = format!("name={name}&parent_id={shows}");
            let reply = side.post("/v2/files/create-folder", &form).unwrap();
            fixture::id(&reply.json().unwrap()["file"]).unwrap()
        };
        let send = |path: &str, id: u64| {
            let sent = side.post(path, &format!("file_ids={id}"));
            sent.map(|answer| answer.status).ok()
        };
        let (delete, for_good) = ("/v2/files/delete", "/v2/files/delete?skip_trash=true");
        let (restore, empty) = ("/v2/trash/restore", "/v2/trash/delete");

        let one = folder("one");
        assert_eq!((send(restore, one), send(empty, one)), (None, None));
        assert_eq!(send(delete, one), Some(200));
        assert_eq!(send(delete, one), None);
        assert_eq!(send(restore, one), Some(200));
        let moved = other.post(
            "/v2/files/move",
            &format!("file_ids={one}&parent_id={films}"),
        );
        assert_eq!(moved.unwrap().status, 200);
        for path in [delete, for_good, restore, empty] {
            assert_eq!(send(path, one), None, "{path}");
        }
        assert_eq!(side.get(&format!("/v2/files/{one}")).unwrap().status, 200);

        let two = folder("two");
        assert_eq!(send(for_good, two), Some(200));
        assert_eq!(send(delete, two), Some(200));
    }
}
