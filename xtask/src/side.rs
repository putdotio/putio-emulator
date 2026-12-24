use std::collections::BTreeMap;
use std::error::Error;

use serde_json::{Map, Value, json};
use ureq::http::{Request, Uri};
use ureq::{Agent, SendBody};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

const ORIGIN: &str = "http://127.0.0.1:4330";
const MAX_BODY: u64 = 32 * 1024 * 1024;
const HEADERS: [&str; 9] = [
    "access-control-allow-credentials",
    "access-control-allow-origin",
    "access-control-expose-headers",
    "cache-control",
    "content-disposition",
    "content-range",
    "content-type",
    "location",
    "accept-ranges",
];

/// The only requests that the comparison may send. `{}` stands for any name.
const ALLOWED: &[(&str, &str)] = &[
    ("GET", "/v2/oauth2/validate"),
    ("GET", "/v2/account/info"),
    ("GET", "/v2/account/settings"),
    ("GET", "/v2/config"),
    ("GET", "/v2/files/list"),
    ("OPTIONS", "/v2/files/list"),
    ("POST", "/v2/files/list/continue"),
    ("GET", "/v2/files/{}/subtitles"),
    ("GET", "/v2/files/{}/subtitles/{}"),
    ("GET", "/v2/files/{}/next-file"),
    ("GET", "/v2/files/{}/start-from"),
    ("POST", "/v2/files/{}/start-from/set"),
    ("GET", "/v2/files/{}/start-from/delete"),
    ("GET", "/v2/files/{}/mp4"),
    ("GET", "/v2/files/{}/mp4/stream"),
    ("GET", "/v2/files/{}/stream"),
    ("GET", "/v2/files/{}/hls/media.m3u8"),
    ("GET", "/hls/playlist/{}/{}"),
    ("GET", "/hls/stream-new/{}/{}"),
    ("GET", "/hls/stream/{}/{}"),
    ("GET", "/stream/{}"),
    ("HEAD", "/stream/{}"),
    ("POST", "/v2/files/set-sort-by"),
    ("POST", "/v2/files/create-folder"),
    ("POST", "/v2/files/upload"),
    ("POST", "/v2/files/delete"),
];

/// One put.io: the live one or `putemu`. Both answer the same questions.
pub struct Side {
    agent: Agent,
    base: String,
    token: String,
    pub download_token: String,
    names: BTreeMap<u64, String>,
    /// The folder that stands for the root folder on the live side.
    pub root: u64,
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
            .user_agent("putemu-compare")
            .build()
            .into();
        let mut side = Self {
            agent,
            base: base.to_owned(),
            token: token.to_owned(),
            download_token: String::new(),
            names: BTreeMap::new(),
            root: 0,
        };
        let info = side.json("/v2/account/info?download_token=1")?;
        side.download_token = info["info"]["download_token"]
            .as_str()
            .ok_or("no download token")?
            .to_owned();
        Ok(side)
    }

    pub fn name(&mut self, id: u64, name: String) {
        self.names.insert(id, name);
    }

    pub fn id(&self, name: &str) -> Result<u64> {
        self.names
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
        body: Option<(&str, &[u8])>,
    ) -> Result<Answer> {
        let mut url = if path.starts_with("http") {
            path.to_owned()
        } else {
            self.base.clone() + path
        };
        self.check(method, &url)?;
        let token = match token {
            Token::Account => Some(self.token.as_str()),
            Token::Download => Some(self.download_token.as_str()),
            Token::Is(token) => Some(token),
            Token::None => None,
        };
        if let Some(token) = token {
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
        let sent =
            match body {
                Some((content_type, bytes)) => {
                    let request = request.header("content-type", content_type);
                    self.agent.run(request.body(SendBody::from_owned_reader(
                        std::io::Cursor::new(bytes.to_vec()),
                    ))?)
                }
                None => self.agent.run(request.body(())?),
            };
        // The URL has the token, so the error must not carry it.
        let mut response = sent.map_err(|_| format!("{method} request did not finish"))?;
        let headers = response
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
        Ok(Answer {
            status,
            headers,
            bytes,
        })
    }

    fn check(&self, method: &str, url: &str) -> Result<()> {
        let uri: Uri = url.parse().map_err(|_| "the address is not valid")?;
        let base: Uri = self.base.parse()?;
        let same = uri.scheme() == base.scheme() && uri.authority() == base.authority();
        let live = base.host() == Some("api.put.io")
            && uri.scheme_str() == Some("https")
            && uri.host().is_some_and(|host| host.ends_with(".put.io"));
        if !same && !live {
            return Err(format!("{method} goes to a host that is not put.io").into());
        }
        let allowed = ALLOWED
            .iter()
            .any(|(known, shape)| *known == method && fits(shape, uri.path()));
        if allowed {
            Ok(())
        } else {
            Err(format!("{method} request is not in the list of allowed requests").into())
        }
    }

    pub fn get(&self, path: &str) -> Result<Answer> {
        self.send("GET", path, Token::Account, &[], None)
    }

    pub fn post(&self, path: &str, form: &str) -> Result<Answer> {
        let body = Some(("application/x-www-form-urlencoded", form.as_bytes()));
        self.send("POST", path, Token::Account, &[], body)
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
        } else if content_type.starts_with("text/html") || content_type.starts_with("image/") {
            json!("not compared")
        } else if content_type == "video/MP2T" {
            json!({ "first_byte": answer.bytes.first(), "empty": answer.bytes.is_empty() })
        } else {
            json!({ "length": answer.bytes.len(), "crc32": crc32fast::hash(&answer.bytes) })
        };
        json!({ "status": answer.status, "headers": headers, "body": body })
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
                .filter(|item| self.root == 0 || item[0] != self.root)
                .map(|item| self.value(name, item, keys))
                .collect(),
            Value::Number(number) if self.root > 0 && number.as_u64() == Some(self.root) => {
                json!(0)
            }
            Value::Number(number) => {
                match number
                    .as_u64()
                    .and_then(|id| Some((id, self.names.get(&id)?)))
                {
                    Some((id, file)) if id > 0 => json!(format!("<{file}>")),
                    _ => value.clone(),
                }
            }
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
        if is_time(text) {
            return "<time>".to_owned();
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
        for part in path.split('/') {
            plain.push('/');
            let named = part.parse().ok().and_then(|id| self.names.get(&id));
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

fn fits(shape: &str, path: &str) -> bool {
    shape.split('/').count() == path.split('/').count()
        && shape
            .split('/')
            .zip(path.split('/'))
            .all(|(expected, part)| expected == part || (expected == "{}" && !part.is_empty()))
}

/// Numbers keys by first use, so two uses of one key stay equal.
fn key(text: &str, keys: &mut Vec<String>) -> String {
    let index = keys
        .iter()
        .position(|known| known == text)
        .unwrap_or_else(|| {
            keys.push(text.to_owned());
            keys.len() - 1
        });
    format!("<key {}>", index + 1)
}

fn is_time(text: &str) -> bool {
    text.len() == 19
        && text.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_every_request_that_is_not_in_the_list() {
        let side = |base: &str| Side {
            agent: Agent::new_with_defaults(),
            base: base.to_owned(),
            token: String::new(),
            download_token: String::new(),
            names: BTreeMap::new(),
            root: 0,
        };
        let live = side("https://api.put.io");
        for (method, url) in [
            ("GET", "https://api.put.io/v2/files/list?parent_id=1"),
            ("GET", "https://api.put.io/v2/files/1/stream"),
            ("POST", "https://upload.put.io/v2/files/upload"),
        ] {
            assert!(live.check(method, url).is_ok(), "{method} {url}");
        }
        for (method, url) in [
            ("POST", "https://api.put.io/v2/files/move"),
            ("DELETE", "https://api.put.io/v2/files/list"),
            ("POST", "https://api.put.io/v2/files/1/stream"),
            ("GET", "https://api.put.io/v2/files/1/stream/more"),
            ("GET", "https://api.put.io/v2/files//stream"),
            ("GET", "http://api.put.io/v2/files/list"),
            ("GET", "https://put.io.example.com/v2/files/list"),
            ("GET", "https://example.com/v2/files/list"),
        ] {
            assert!(live.check(method, url).is_err(), "{method} {url}");
        }
        let ours = side("http://127.0.0.1:7888");
        assert!(ours.check("GET", "http://127.0.0.1:7888/v2/config").is_ok());
        assert!(ours.check("GET", "https://api.put.io/v2/config").is_err());
        let refused = ours.post("/v2/files/move", "").err().unwrap().to_string();
        assert!(refused.contains("not in the list"), "{refused}");
    }
}
