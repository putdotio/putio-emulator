use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{fs, io};

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::http::request::Parts;
use axum::http::{
    HeaderMap, HeaderName, HeaderValue, Method as HttpMethod, Request, StatusCode, header,
};
use axum::response::Response;
use jiff::Timestamp;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::api::{self, ApiError, Call, Reply};
use crate::control::{self, Running};
use crate::fault;
use crate::log::Entry;
use crate::media::{Range, byte_range};
use crate::operation::{self, Method, Values};
use crate::world::{Options, Setup, World};

const BODY_LIMIT: usize = 1024 * 1024;
const LAST_MODIFIED: &str = "Mon, 05 Jan 2026 12:00:00 GMT";

/// Sees each request, with the address of its world.
pub type Watcher = Box<dyn Fn(&Setup, &Entry) + Send + Sync>;

/// The running program. Its worlds share nothing else.
pub struct App {
    pub secret: String,
    pub watcher: Watcher,
    /// The files that tell the other commands where each world is.
    running: Mutex<Vec<PathBuf>>,
    /// How many worlds it made so far.
    worlds: AtomicU64,
    /// True when it stops. Every world that still answers holds a receiver.
    stop: watch::Sender<bool>,
}

/// One world and the program that it runs in.
pub struct Host {
    pub app: Arc<App>,
    pub world: Mutex<World>,
}

/// A panic in one request must not take the other requests down with it.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn new(secret: String, watcher: Watcher) -> Arc<Self> {
        Arc::new(Self {
            secret,
            watcher,
            running: Mutex::default(),
            worlds: AtomicU64::new(0),
            stop: watch::Sender::new(false),
        })
    }

    /// Makes a world that answers on its own port. Port 0 takes a free one.
    pub fn open(self: &Arc<Self>, port: u16, options: Options) -> io::Result<Arc<Host>> {
        let mut running = lock(&self.running);
        if *self.stop.borrow() {
            return Err(io::Error::other("putemu stops"));
        }
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let address = listener.local_addr()?;
        let secret = self.secret.clone();
        running.push(Running { address, secret }.save()?);
        let number = self.worlds.fetch_add(1, Ordering::Relaxed) + 1;
        let host = Arc::new(Host {
            app: Arc::clone(self),
            world: Mutex::new(World::new(Setup::new(number, address, options))),
        });
        let router = Router::new().fallback(handle).with_state(Arc::clone(&host));
        let mut stopping = self.stop.subscribe();
        let open = self.stop.subscribe();
        tokio::spawn(async move {
            let stopped = async move {
                let _ = stopping.wait_for(|stop| *stop).await;
            };
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(stopped)
                .await;
            drop(open);
        });
        Ok(host)
    }

    /// Another putemu can take a port as soon as it is free, and then owns the file.
    fn stop_worlds(&self) {
        let mut running = lock(&self.running);
        for file in running.drain(..) {
            if let Err(error) = fs::remove_file(&file)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!("putemu: cannot remove {}: {error}", file.display());
            }
        }
        self.stop.send_replace(true);
    }

    /// Takes no new requests and waits for the replies that are under way.
    pub async fn close(&self) {
        self.stop_worlds();
        self.stop.closed().await;
    }
}

async fn handle(State(host): State<Arc<Host>>, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, BODY_LIMIT).await.ok();
    if let Some(path) = parts.uri.path().strip_prefix(control::PREFIX) {
        return match body {
            Some(body) => control::handle(&host, path, &parts, &body),
            None => too_large(),
        };
    }
    let mut response = if parts.method == HttpMethod::OPTIONS {
        preflight(&parts.headers)
    } else {
        reply(&host, &parts, body.as_ref()).await
    };
    if response.status() != StatusCode::RANGE_NOT_SATISFIABLE {
        allow_origin(&parts.headers, response.headers_mut());
    }
    response
}

async fn reply(host: &Host, parts: &Parts, body: Option<&Bytes>) -> Response {
    let path = parts.uri.path();
    let method = Method::of_request(parts.method.as_str());
    let Some((operation, values)) = method.and_then(|method| operation::find(method, path)) else {
        let missing = format!("{} {path}", parts.method);
        let error = ApiError::unknown(format!("putemu does not know {missing} yet"));
        return record(host, parts, None, None, Vec::new(), error_reply(&error));
    };
    let file = values.id;
    let query = pairs(parts.uri.query().unwrap_or_default().as_bytes());
    let refuse = |response| {
        let unknown = operation::unknown_options(operation, &query, &Values::new());
        record(host, parts, Some(operation), file, unknown, response)
    };
    let Some(body) = body else {
        return refuse(too_large());
    };
    let (form, json) = match form_values(&parts.headers, body) {
        Ok(values) => values,
        Err(error) => return refuse(error_reply(&error)),
    };
    let unknown = operation::unknown_options(operation, &query, &form);
    let response = fault::around(host, operation, || {
        let token = token(&parts.headers, &query);
        let mut guard = lock(&host.world);
        let world = &mut *guard;
        let call = Call {
            operation,
            path: values,
            session: token.and_then(|token| world.session(&token)),
            query,
            form,
            json,
            setup: &world.setup,
            base: &base(&world.setup, &parts.headers),
            now: Timestamp::now(),
        };
        let result = api::answer(&mut world.state, &call);
        drop(guard);
        match result {
            Ok(reply) => send(reply, &parts.headers),
            Err(error) => error_reply(&error),
        }
    })
    .await;
    record(host, parts, Some(operation), file, unknown, response)
}

/// Marks a reply that says what `putemu` does not know.
#[derive(Clone)]
struct Unknown;

/// Adds the request to the log and passes the reply on.
fn record(
    host: &Host,
    parts: &Parts,
    operation: Option<&'static operation::Operation>,
    file: Option<u64>,
    unknown_options: Vec<String>,
    response: Response,
) -> Response {
    let mut world = lock(&host.world);
    let entry = world.log.add(Entry {
        number: 0,
        method: parts.method.to_string(),
        path: operation
            .map_or(parts.uri.path(), |operation| operation.path)
            .to_owned(),
        operation: operation.map(|operation| operation.name),
        file,
        status: response.status().as_u16(),
        unknown: !unknown_options.is_empty() || response.extensions().get::<Unknown>().is_some(),
        unknown_options,
    });
    let setup = world.setup.clone();
    drop(world);
    (host.app.watcher)(&setup, &entry);
    response
}

fn base(setup: &Setup, headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .map_or_else(|| setup.url(), |host| format!("http://{host}"))
}

fn pairs(text: &[u8]) -> Values {
    form_urlencoded::parse(text).into_owned().collect()
}

/// The fields of the body as text, and the body itself when it is JSON.
fn form_values(headers: &HeaderMap, body: &Bytes) -> Result<(Values, Value), ApiError> {
    if body.is_empty() {
        return Ok((Values::new(), Value::Null));
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default();
    match content_type {
        "application/x-www-form-urlencoded" => Ok((pairs(body), Value::Null)),
        "application/json" => match serde_json::from_slice(body) {
            Ok(Value::Object(object)) => {
                let fields = object
                    .iter()
                    .map(|(name, value)| match value {
                        Value::String(text) => (name.clone(), text.clone()),
                        other => (name.clone(), other.to_string()),
                    })
                    .collect();
                Ok((fields, Value::Object(object)))
            }
            _ => Err(ApiError::new(
                400,
                "BadRequest",
                "The body is not a JSON object",
            )),
        },
        other => Err(ApiError::unknown(format!(
            "putemu does not read a body of type '{other}' yet"
        ))),
    }
}

fn token(headers: &HeaderMap, query: &Values) -> Option<String> {
    let from_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("token")
        })
        .map(|(_, token)| token.to_owned());
    from_header.or_else(|| query.get("oauth_token").cloned())
}

pub fn json_reply(status: StatusCode, body: &Value) -> Response {
    build(
        status,
        &[(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
}

pub fn error_reply(error: &ApiError) -> Response {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = json_reply(status, &error.body());
    if error.is_unknown() {
        response.extensions_mut().insert(Unknown);
    }
    response
}

fn too_large() -> Response {
    json_reply(StatusCode::PAYLOAD_TOO_LARGE, &json!({ "status": "ERROR" }))
}

fn build(status: StatusCode, headers: &[(HeaderName, &str)], body: impl Into<Body>) -> Response {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    for (name, value) in headers {
        if let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn send(reply: Reply, headers: &HeaderMap) -> Response {
    match reply {
        Reply::Json(body) => json_reply(StatusCode::OK, &body),
        Reply::Redirect(location) => build(
            StatusCode::FOUND,
            &[
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::LOCATION, &location),
            ],
            "<!doctype html>\n<title>Redirecting...</title>\n",
        ),
        Reply::Text {
            content_type,
            text,
            download_name,
            cache_control,
        } => {
            let mut response = build(
                StatusCode::OK,
                &[(header::CONTENT_TYPE, content_type)],
                text,
            );
            if let Some(value) = cache_control {
                set(&mut response, header::CACHE_CONTROL, value);
            }
            if let Some(name) = download_name {
                set(
                    &mut response,
                    header::CONTENT_DISPOSITION,
                    &disposition("attachment", &name),
                );
            }
            response
        }
        Reply::Content {
            content_type,
            bytes,
            name,
        } => {
            let range = headers
                .get(header::RANGE)
                .and_then(|value| value.to_str().ok());
            content(content_type, bytes, name.as_deref(), range)
        }
    }
}

fn content(
    content_type: &str,
    bytes: &'static [u8],
    name: Option<&str>,
    range: Option<&str>,
) -> Response {
    let length = bytes.len();
    let (status, body, content_range) = match byte_range(range, length) {
        Range::Whole => (StatusCode::OK, bytes, None),
        Range::Part { start, end } => (
            StatusCode::PARTIAL_CONTENT,
            bytes.get(start..end).unwrap_or_default(),
            Some(format!("bytes {start}-{}/{length}", end.saturating_sub(1))),
        ),
        Range::Impossible => (
            StatusCode::RANGE_NOT_SATISFIABLE,
            "invalid range: failed to overlap\n".as_bytes(),
            Some(format!("bytes */{length}")),
        ),
    };
    let mut response = build(
        status,
        &[
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        Bytes::from_static(body),
    );
    match content_range {
        Some(content_range) => set(&mut response, header::CONTENT_RANGE, &content_range),
        None => set(&mut response, header::ACCEPT_RANGES, "bytes"),
    }
    if let Some(name) = name {
        set(
            &mut response,
            header::CONTENT_DISPOSITION,
            &disposition("inline", name),
        );
        set(&mut response, header::LAST_MODIFIED, LAST_MODIFIED);
    }
    response
}

fn set(response: &mut Response, name: HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) {
        response.headers_mut().insert(name, value);
    }
}

fn disposition(kind: &str, name: &str) -> String {
    format!("{kind}; filename=\"{}\"", name.replace('"', "'"))
}

fn preflight(headers: &HeaderMap) -> Response {
    let mut response = build(
        StatusCode::OK,
        &[
            (
                header::ACCESS_CONTROL_ALLOW_METHODS,
                "DELETE, GET, HEAD, OPTIONS, PATCH, POST, PUT",
            ),
            (header::ACCESS_CONTROL_MAX_AGE, "86400"),
        ],
        Body::empty(),
    );
    if let Some(names) = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_HEADERS, names.clone());
    }
    response
}

fn allow_origin(request: &HeaderMap, response: &mut HeaderMap) {
    response.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = request.get(header::ORIGIN) {
        response.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        response.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        let is_content = response.contains_key(header::ACCEPT_RANGES)
            || response.contains_key(header::CONTENT_RANGE);
        let exposed = if is_content {
            "Content-Length,Content-Range,Accept-Ranges"
        } else {
            "Putio-Client-IP, Putio-Version"
        };
        response.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(exposed),
        );
    }
}
