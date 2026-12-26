use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{fs, io};

use axum::Router;
use axum::body::{Body, BodyDataStream, Bytes, to_bytes};
use axum::extract::State;
use axum::http::request::Parts;
use axum::http::uri::PathAndQuery;
use axum::http::{
    HeaderMap, HeaderName, HeaderValue, Method as HttpMethod, Request, StatusCode, header,
};
use axum::response::Response;
use axum::serve::{Listener, ListenerExt};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::api::{self, ApiError, Call, Reply};
use crate::area::updates::Connection;
use crate::area::uploads;
use crate::control::{self, Running};
use crate::fault::{self, Chosen, Mark};
use crate::log::{Entry, Record};
use crate::media::{Range, byte_range};
use crate::operation::{self, Method, Operation, PathValues, Target, Values};
use crate::updates::Source;
use crate::upload::{self, Stopped, Unfinished};
use crate::visitor;
use crate::world::{Life, Options, Setup, World};

/// More than any client sends. These are not limits of put.io.
const BODY_LIMIT: usize = 1024 * 1024;
const ADDRESS_LIMIT: usize = 16 * 1024;
const OPTION_LIMIT: usize = 200;
/// What a control hears that began before a reset.
pub const STARTED_AGAIN: &str = "putemu started this world again first";
const LAST_MODIFIED: &str = "Mon, 05 Jan 2026 12:00:00 GMT";

/// Sees each request, with the address of its world.
pub type Watcher = Box<dyn Fn(&Setup, &Entry) + Send + Sync>;

/// The running program. Its worlds share nothing else.
pub struct App {
    pub secret: String,
    pub watcher: Watcher,
    /// For each world, the file that tells the other commands where it is.
    running: Mutex<BTreeMap<u64, PathBuf>>,
    /// How many worlds it made so far.
    worlds: AtomicU64,
    /// True when it stops. Every world that still answers holds a receiver.
    stop: watch::Sender<bool>,
}

/// One world and the program that it runs in.
pub struct Host {
    pub app: Arc<App>,
    pub world: Mutex<World>,
    /// True when this world closes. Its port holds a receiver.
    port: watch::Sender<bool>,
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
        let port = watch::Sender::new(false);
        let taken = port.subscribe();
        let listener = TcpListener::from_std(listener)?.tap_io(move |stream| {
            // The listener owns this receiver, so it goes away with the port.
            let _ = &taken;
            // Without it, a reply in two pieces can wait 40 ms for the client.
            let _ = stream.set_nodelay(true);
        });
        let address = listener.local_addr()?;
        let secret = self.secret.clone();
        let file = Running { address, secret }.save()?;
        let number = self.worlds.fetch_add(1, Ordering::Relaxed) + 1;
        running.insert(number, file);
        let host = Arc::new(Host {
            app: Arc::clone(self),
            world: Mutex::new(World::new(Setup::new(number, address, options))),
            port,
        });
        let router = Router::new().fallback(handle).with_state(Arc::clone(&host));
        let mut stopping = self.stop.subscribe();
        let mut closing = host.port.subscribe();
        let open = self.stop.subscribe();
        tokio::spawn(async move {
            let stopped = async move {
                tokio::select! {
                    _ = stopping.wait_for(|stop| *stop) => {}
                    _ = closing.wait_for(|close| *close) => {}
                }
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
        for file in std::mem::take(&mut *running).values() {
            remove(file);
        }
        self.stop.send_replace(true);
    }

    /// Takes no new requests and waits for the replies that are under way.
    pub async fn close(&self) {
        self.stop_worlds();
        self.stop.closed().await;
    }
}

fn remove(file: &Path) {
    if let Err(error) = fs::remove_file(file)
        && error.kind() != io::ErrorKind::NotFound
    {
        crate::warn(format_args!("cannot remove {}: {error}", file.display()));
    }
}

impl Host {
    /// Ends this world and everything open in it. Its port is free when this returns.
    pub async fn close(&self, life: &Life) -> Result<(), &'static str> {
        let number = {
            let mut world = self.enter(life).ok_or(STARTED_AGAIN)?;
            if world.setup.number == 1 {
                return Err("the first emulator ends only with putemu itself");
            }
            world.close();
            world.setup.number
        };
        if let Some(file) = lock(&self.app.running).remove(&number) {
            remove(&file);
        }
        self.port.send_replace(true);
        self.port.closed().await;
        Ok(())
    }

    /// The world, but only for a request that came after the last reset.
    pub fn enter(&self, life: &Life) -> Option<MutexGuard<'_, World>> {
        let mut world = lock(&self.world);
        if life.is_over() {
            return None;
        }
        world.settle();
        Some(world)
    }
}

async fn handle(State(host): State<Arc<Host>>, request: Request<Body>) -> Response {
    if !visitor::is_local(request.headers()) {
        return error_reply(&ApiError::foreign()).map(Body::from);
    }
    let life = lock(&host.world).life();
    let (parts, body) = request.into_parts();
    if let Some(path) = parts.uri.path().strip_prefix(control::PREFIX) {
        return match to_bytes(body, BODY_LIMIT).await {
            Ok(body) => control::handle(&host, &life, path, &parts, &body).await,
            Err(_) => too_large(),
        }
        .map(Body::from);
    }
    let mut ended = life.clone();
    let reply = tokio::select! {
        biased;
        () = ended.over() => None,
        reply = reply(&host, &life, &parts, body) => Some(reply),
    };
    let mut response = match reply {
        Some((mut reply, fault)) if !life.is_over() => {
            let connection = reply.extensions_mut().remove::<Connection>();
            let updates = connection
                .map(|connection| Source::updates(Arc::clone(&host), life.clone(), connection));
            fault::send(reply, updates, fault, life)
        }
        _ => error_reply(&ApiError::reset()).map(Body::from),
    };
    if response.status() != StatusCode::RANGE_NOT_SATISFIABLE {
        if parts.uri.path().starts_with(uploads::TUS.0) && parts.method != HttpMethod::OPTIONS {
            let version = HeaderValue::from_static(uploads::TUS_VERSION);
            response.headers_mut().insert(uploads::TUS.1, version);
        }
        allow_origin(&parts.headers, response.headers_mut());
    }
    response
}

/// Every step enters the world again, because a reset can come between them.
async fn reply(
    host: &Arc<Host>,
    life: &Life,
    parts: &Parts,
    body: Body,
) -> (Response<Bytes>, Option<Chosen>) {
    if parts.method == HttpMethod::OPTIONS {
        return (preflight(&parts.headers), None);
    }
    let path = parts.uri.path();
    let method = Method::of_request(parts.method.as_str());
    let found = method.and_then(|method| operation::find(method, path));
    let query = pairs(parts.uri.query().unwrap_or_default().as_bytes());
    let target = found
        .as_ref()
        .map(|(operation, values)| Target::of(operation, values, &query))
        .unwrap_or_default();
    let mut open = Open::new(host, life, parts, (found.as_ref(), target));
    let mut body = body.into_data_stream();
    let address = parts.uri.path_and_query().map_or("", PathAndQuery::as_str);
    let is_upload = found
        .as_ref()
        .is_some_and(|(operation, _)| operation.is_upload());
    let takes_text = found
        .as_ref()
        .is_some_and(|(operation, _)| operation.form.iter().any(|(name, _)| *name == "text"));
    let read = if is_upload {
        Err(("putemu keeps no copy of an upload".to_owned(), too_large()))
    } else {
        match small(&mut body).await {
            Ok(Some(body)) => form_values(&parts.headers, &body, takes_text)
                .map_err(|error| (error.message.clone(), error_reply(&error))),
            Ok(None) => Err((format!("it has more than {BODY_LIMIT} bytes"), too_large())),
            Err(Left) => return (too_large(), None),
        }
    };
    keep(host, life, parts, &query, &read);
    let read = read.map_err(|(_, response)| response);
    let read = read.and_then(|(form, json)| {
        if address.len() > ADDRESS_LIMIT || is_too_much(&query) || is_too_much(&form) {
            return Err(too_large());
        }
        Ok((form, json))
    });
    let Some((operation, values)) = found else {
        let missing = format!("{} {path}", parts.method);
        let error = ApiError::unknown(format!("putemu does not know {missing} yet"));
        let response = error_reply(&error);
        open.close(&response);
        return (response, None);
    };
    open.entry.unknown_options = operation::unknown_options(operation, &query, &Values::new());
    let (mut form, json) = match read {
        Err(response) if !is_upload => {
            open.close(&response);
            return (response, None);
        }
        read => read.unwrap_or_default(),
    };
    open.entry.unknown_options = operation::unknown_options(operation, &query, &form);
    let token = token(&parts.headers, &query).or_else(|| match operation.name {
        // The browser names the public link of a page with `id`.
        "sharing.public" => query.get("id").cloned(),
        _ => None,
    });
    let wanted = (operation.name, target);
    let mut fault = Chosen::new(host, life, wanted, &open.entry.fault);
    let work = async {
        if let Some(reply) = fault::before(&mut fault, operation).await {
            return Some(reply);
        }
        let mut upload = None;
        if is_upload {
            let headers = &parts.headers;
            let found = (operation, &values);
            let token = token.as_deref();
            let received =
                upload::receive(host, life, found, token, headers, &mut body, &mut fault);
            match received.await {
                Ok((fields, unfinished)) => (form, upload) = (fields, Some(unfinished)),
                Err(Stopped::Refused(error)) => return Some(error_reply(&error)),
                Err(Stopped::Left) => return None,
            }
            open.entry.unknown_options = operation::unknown_options(operation, &query, &form);
        }
        let Some(mut guard) = host.enter(life) else {
            return Some(error_reply(&ApiError::reset()));
        };
        let world = &mut *guard;
        let call = Call {
            operation,
            path: values,
            headers: &parts.headers,
            session: token.as_deref().and_then(|token| world.session(token)),
            query,
            form,
            json,
            upload: upload.as_ref().map(Unfinished::turn),
            now: world.now(),
            setup: &world.setup,
            base: &base(&world.setup, &parts.headers),
        };
        let result = api::answer(&mut world.state, &call);
        drop(guard);
        let reply = match result {
            Ok(reply) => whole(reply, &parts.headers),
            Err(error) => error_reply(&error),
        };
        Some(reply)
    };
    let answered = work.await;
    if let Some(reply) = &answered {
        fault::after(&mut fault, &parts.method, reply).await;
    }
    // A client can miss a reply that comes before it has sent everything.
    let has_left = is_upload && upload::discard(&mut body).await.is_err();
    match answered {
        Some(response) if !has_left => {
            open.close(&response);
            (response, fault)
        }
        _ => (too_large(), None),
    }
}

/// The client went away before it sent everything.
pub struct Left;

/// Reads a whole body, or nothing when it is too large.
async fn small(body: &mut BodyDataStream) -> Result<Option<Bytes>, Left> {
    let mut bytes = Vec::new();
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|_| Left)?;
        if bytes.len() + piece.len() > BODY_LIMIT {
            return Ok(None);
        }
        bytes.extend_from_slice(&piece);
    }
    Ok(Some(bytes.into()))
}

/// Marks a reply that says what `putemu` does not know.
#[derive(Clone)]
struct Unknown;

/// The fields of a body and its JSON, or why there are none and what to reply.
type Read = Result<(Values, Value), (String, Response<Bytes>)>;

/// Keeps the whole request, if a test asked for it.
fn keep(host: &Host, life: &Life, parts: &Parts, query: &Values, read: &Read) {
    let Some(mut world) = host.enter(life) else {
        return;
    };
    if world.records.is_none() {
        return;
    }
    let (form, json, body_missing) = match read {
        Ok((form, json)) => (form.clone(), json.clone(), None),
        Err((reason, _)) => (Values::new(), Value::Null, Some(reason.clone())),
    };
    let mut record = Record {
        method: parts.method.to_string(),
        path: parts.uri.path().to_owned(),
        query: query.clone(),
        form,
        json,
        body_missing,
        authorization: parts
            .headers
            .get(header::AUTHORIZATION)
            .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned()),
    };
    record.hide_tokens(|token| {
        world.session(token).is_some()
            || world
                .setup
                .expired_tokens
                .iter()
                .any(|expired| expired == token)
    });
    if let Some(records) = &mut world.records {
        records.add(record);
    }
}

/// A request without a reply so far. It goes to the log in any case, also when the client
/// leaves and nothing else of the request goes on.
struct Open<'a> {
    host: &'a Host,
    life: &'a Life,
    entry: Entry,
}

impl<'a> Open<'a> {
    fn new(
        host: &'a Host,
        life: &'a Life,
        parts: &Parts,
        (found, target): (Option<&(&'static Operation, PathValues)>, Target),
    ) -> Self {
        let path = found.map_or(parts.uri.path(), |(operation, _)| operation.path);
        let entry = Entry {
            number: 0,
            method: parts.method.to_string(),
            path: path.to_owned(),
            operation: found.map(|(operation, _)| operation.name),
            file: target.file,
            segment: target.segment,
            status: None,
            unknown: false,
            unknown_options: Vec::new(),
            fault: Mark::default(),
        };
        Self { host, life, entry }
    }

    fn close(mut self, response: &Response<Bytes>) {
        self.entry.status = Some(response.status().as_u16());
        self.entry.unknown = response.extensions().get::<Unknown>().is_some();
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let Some(mut world) = self.host.enter(self.life) else {
            return;
        };
        self.entry.unknown |= !self.entry.unknown_options.is_empty();
        let entry = world.log.add(self.entry.clone());
        let setup = world.setup.clone();
        drop(world);
        (self.host.app.watcher)(&setup, &entry);
    }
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

fn is_too_much(values: &Values) -> bool {
    values.len() > OPTION_LIMIT || values.keys().any(|name| name.len() > OPTION_LIMIT)
}

/// The fields of the body as text, and the body itself when it is JSON.
fn form_values(
    headers: &HeaderMap,
    body: &Bytes,
    takes_text: bool,
) -> Result<(Values, Value), ApiError> {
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
        "text/plain" if takes_text => {
            let text = String::from_utf8_lossy(body).into_owned();
            Ok((Values::from([("text".to_owned(), text)]), Value::Null))
        }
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

pub fn json_reply(status: StatusCode, body: &Value) -> Response<Bytes> {
    build(
        status,
        &[(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
}

pub fn error_reply(error: &ApiError) -> Response<Bytes> {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = json_reply(status, &error.body());
    if error.is_unknown() {
        response.extensions_mut().insert(Unknown);
    }
    response
}

fn too_large() -> Response<Bytes> {
    json_reply(StatusCode::PAYLOAD_TOO_LARGE, &json!({ "status": "ERROR" }))
}

fn build(
    status: StatusCode,
    headers: &[(HeaderName, &str)],
    body: impl Into<Bytes>,
) -> Response<Bytes> {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    for (name, value) in headers {
        if let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn whole(reply: Reply, headers: &HeaderMap) -> Response<Bytes> {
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
        Reply::Updates(connection) => {
            let headers = [
                (
                    header::CONTENT_TYPE,
                    "application/javascript; charset=UTF-8",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ];
            let mut response = build(StatusCode::OK, &headers, Bytes::new());
            response.extensions_mut().insert(connection);
            response
        }
        Reply::Empty { status, headers } => {
            let mut response = Response::new(Bytes::new());
            *response.status_mut() = StatusCode::from_u16(status).unwrap_or_default();
            for (name, value) in headers {
                set(&mut response, HeaderName::from_static(name), &value);
            }
            response
        }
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
    bytes: Bytes,
    name: Option<&str>,
    range: Option<&str>,
) -> Response<Bytes> {
    let length = bytes.len();
    let (status, body, content_range) = match byte_range(range, length) {
        Range::Whole => (StatusCode::OK, bytes, None),
        Range::Part { start, end } => (
            StatusCode::PARTIAL_CONTENT,
            bytes.slice(start..end),
            Some(format!("bytes {start}-{}/{length}", end.saturating_sub(1))),
        ),
        Range::Impossible => (
            StatusCode::RANGE_NOT_SATISFIABLE,
            Bytes::from_static(b"invalid range: failed to overlap\n"),
            Some(format!("bytes */{length}")),
        ),
    };
    let mut response = build(
        status,
        &[
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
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

fn set(response: &mut Response<Bytes>, name: HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) {
        response.headers_mut().insert(name, value);
    }
}

fn disposition(kind: &str, name: &str) -> String {
    format!("{kind}; filename=\"{}\"", name.replace('"', "'"))
}

fn preflight(headers: &HeaderMap) -> Response<Bytes> {
    let mut response = build(
        StatusCode::OK,
        &[
            (
                header::ACCESS_CONTROL_ALLOW_METHODS,
                "DELETE, GET, HEAD, OPTIONS, PATCH, POST, PUT",
            ),
            (header::ACCESS_CONTROL_MAX_AGE, "86400"),
        ],
        Bytes::new(),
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
        let exposed = if response.contains_key(uploads::TUS.1) {
            uploads::EXPOSED
        } else if is_content {
            "Content-Length,Content-Range,Accept-Ranges"
        } else {
            "Putio-Client-IP, Putio-Version"
        };
        response.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static(exposed),
        );
        if response.contains_key(header::RETRY_AFTER) {
            response.append(
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                HeaderValue::from_static("Retry-After"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::area::files::Kind;

    impl Host {
        /// It records and has no port.
        pub fn for_test() -> Arc<Self> {
            let options = Options {
                record: true,
                ..Options::default()
            };
            let setup = Setup::new(1, ([127, 0, 0, 1], 1).into(), options);
            Arc::new(Self {
                app: App::new(String::new(), Box::new(|_, _| {})),
                world: Mutex::new(World::new(setup)),
                port: watch::Sender::new(false),
            })
        }
    }

    #[tokio::test]
    async fn a_request_from_before_a_reset_finds_no_world() {
        let host = Host::for_test();
        let old = lock(&host.world).life();
        lock(&host.world).reset();
        let new = lock(&host.world).life();

        for (life, seconds, requests) in [(old, 0, 0), (new, 30, 1)] {
            let request = Request::post("/v2/files/1001/start-from/set?oauth_token=putemu-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"time":30}"#))
                .unwrap();
            let (parts, body) = request.into_parts();
            let _ = reply(&host, &life, &parts, body).await;
            let world = lock(&host.world);
            let file = world.state.files.get(1001).unwrap();
            assert_eq!(
                file.kind,
                Kind::Video {
                    start_from: seconds
                }
            );
            assert_eq!(world.log.entries().count(), requests);
            assert_eq!(world.records.as_ref().unwrap().entries().len(), requests);
        }
    }
}
