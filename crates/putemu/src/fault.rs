use std::future::pending;
use std::io;
use std::num::NonZeroU32;
use std::panic::resume_unwind;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use futures_util::stream;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::sleep;

use crate::api::ApiError;
use crate::area::operations;
use crate::area::updates::Connection;
use crate::operation::{Operation, Target};
use crate::server::{Host, error_reply};
use crate::updates::Source;
use crate::world::Life;

const CHUNK: usize = 64 * 1024;
/// Lets the bytes before a cut leave this machine first.
const FLUSH: Duration = Duration::from_millis(50);

/// Something that goes wrong on purpose, for one operation. With a file or a segment, it
/// leaves the other requests of the operation alone.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub operation: String,
    /// A file, or the folder that a request lists.
    pub file: Option<u64>,
    /// Counts from 1, as in the playlist.
    pub segment: Option<usize>,
    pub effect: Effect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u32>,
    /// How many requests it still acts on. Without it, all of them.
    pub times: Option<u32>,
}

/// When a fault can act.
#[derive(Clone, Copy)]
pub enum Moment {
    Before,
    /// The bytes of an upload come next. Some clients do not say how many.
    Upload(Option<usize>),
    /// The reply is ready. Live updates do not know how many bytes they will have.
    Reply(Option<usize>),
}

/// Bytes count from the start of the reply, also when it is a part of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Status(u16),
    FileNotReachable,
    DelayMs(u32),
    BytesPerSecond(NonZeroU32),
    CutAfter(usize),
    StallAfter(usize),
    ChangeByte(usize),
    /// Ends the connection when this many bytes of the request have arrived.
    StopUploadAfter(usize),
    /// The request does its work, but the client never hears back.
    LoseReply,
    /// The request waits until a test releases it.
    Hold,
    /// The request does its work, but its reply waits until a test releases it.
    HoldReply,
}

impl Effect {
    /// A request or a reply without the bytes of the fault stays as it is.
    fn acts(self, moment: Moment) -> bool {
        match (self, moment) {
            (
                Self::Status(_) | Self::FileNotReachable | Self::DelayMs(_) | Self::Hold,
                Moment::Before,
            )
            | (Self::LoseReply | Self::HoldReply, Moment::Reply(_)) => true,
            (Self::StopUploadAfter(place), Moment::Upload(length)) => {
                length.is_none_or(|length| place < length)
            }
            (Self::BytesPerSecond(_), Moment::Reply(length)) => length != Some(0),
            (
                Self::CutAfter(place) | Self::StallAfter(place) | Self::ChangeByte(place),
                Moment::Reply(length),
            ) => length.is_none_or(|length| place < length),
            _ => false,
        }
    }

    /// The others act on a byte, which can come late or never.
    fn acts_at_once(self) -> bool {
        self.acts(Moment::Before) || matches!(self, Self::LoseReply | Self::HoldReply)
    }
}

/// What a fault did to a request. The log shares it, because a fault can act after the
/// request has its entry.
pub type Mark = Arc<OnceLock<Effect>>;

pub fn write_mark<S: Serializer>(mark: &Mark, serializer: S) -> Result<S::Ok, S::Error> {
    mark.get().serialize(serializer)
}

#[derive(Debug, Default)]
pub struct Faults {
    active: Vec<Active>,
    count: u64,
}

#[derive(Debug)]
struct Active {
    number: u64,
    fault: Fault,
    /// How many requests it changed.
    acted: u64,
    /// How many requests are on their way to its byte. They can still end before it.
    under_way: u32,
    /// Held requests listen here. A release sends, and without a sender they go on.
    gate: watch::Sender<()>,
}

impl Fault {
    pub fn check(&self) -> Result<(), String> {
        let operation = operations()
            .find(|known| known.name == self.operation)
            .ok_or("a fault needs an operation from `putemu operations`")?;
        if matches!(self.effect, Effect::StopUploadAfter(_)) && !operation.is_upload() {
            return Err("only an upload can stop on its way".to_owned());
        }
        if matches!(self.effect, Effect::Status(status) if !(400..600).contains(&status)) {
            return Err("the status of a fault is from 400 to 599".to_owned());
        }
        if self.retry_after_seconds.is_some() && !matches!(self.effect, Effect::Status(_)) {
            return Err("retry_after_seconds requires a status fault".to_owned());
        }
        let name = operation.name;
        if self.effect == Effect::FileNotReachable && name != "files.hls" {
            return Err("file_not_reachable requires files.hls".to_owned());
        }
        if self.file.is_some() && !operation.has_file() {
            return Err(format!("a request for {name} does not name one file"));
        }
        let last = operation.segments();
        if self.segment.is_some() && last == 0 {
            return Err(format!("{name} has no segments"));
        }
        if self.segment.is_some_and(|it| it == 0 || it > last) {
            return Err(format!("{name} has only the segments from 1 to {last}"));
        }
        Ok(())
    }

    /// Whether it acts on everything that the target names.
    fn covers(&self, operation: &str, target: Target) -> bool {
        self.operation == operation
            && (self.file.is_none() || self.file == target.file)
            && (self.segment.is_none() || self.segment == target.segment)
    }

    fn target(&self) -> Target {
        Target {
            file: self.file,
            segment: self.segment,
        }
    }
}

impl Active {
    fn is_spent(&self) -> bool {
        self.fault.times == Some(0)
    }

    fn is_free(&self) -> bool {
        self.fault.times.is_none_or(|times| times > self.under_way)
    }

    fn act(&mut self) {
        self.acted += 1;
        if let Some(times) = &mut self.fault.times {
            *times = times.saturating_sub(1);
        }
    }
}

impl Faults {
    /// The faults have passed their check.
    pub fn new(faults: &[Fault]) -> Self {
        let mut new = Self::default();
        for fault in faults {
            new.push(fault.clone());
        }
        new
    }

    fn push(&mut self, fault: Fault) {
        self.count += 1;
        self.active.push(Active {
            number: self.count,
            fault,
            acted: 0,
            under_way: 0,
            gate: watch::Sender::new(()),
        });
    }

    /// Replaces the faults that act only where this one acts too. A request that they hold
    /// stays held.
    pub fn add(&mut self, fault: Fault) -> Result<(), String> {
        fault.check()?;
        for active in &mut self.active {
            if fault.covers(&active.fault.operation, active.fault.target()) {
                active.fault.times = Some(0);
            }
        }
        self.remove_spent();
        self.push(fault);
        Ok(())
    }

    /// Held requests go on.
    pub fn clear(&mut self) {
        self.active.clear();
    }

    /// Lets the held requests go on and says how many there were.
    pub fn release(&self, operation: &str) -> usize {
        self.active
            .iter()
            .filter(|active| active.fault.operation == operation)
            .map(|active| {
                // A request that goes on stops to count at once.
                let held = active.gate.receiver_count();
                active.gate.send_replace(());
                held
            })
            .sum()
    }

    pub fn list(&self) -> Vec<Value> {
        self.active
            .iter()
            .map(|active| {
                let mut fault = json!(active.fault);
                fault["acted"] = json!(active.acted);
                fault["waiting"] = json!(active.gate.receiver_count());
                fault
            })
            .collect()
    }

    fn remove_spent(&mut self) {
        self.active
            .retain(|active| !active.is_spent() || active.gate.receiver_count() > 0);
    }

    /// The one that names the most comes first, and then the oldest one.
    fn choose(&mut self, operation: &str, target: Target) -> Option<&Active> {
        self.remove_spent();
        self.active
            .iter()
            .filter(|active| active.is_free() && active.fault.covers(operation, target))
            .min_by_key(|active| {
                let Target { file, segment } = active.fault.target();
                u8::from(file.is_none()) + u8::from(segment.is_none())
            })
    }

    /// A chosen fault, unless a test ended it since.
    fn find(&mut self, number: u64) -> Option<&mut Active> {
        self.active
            .iter_mut()
            .find(|active| active.number == number && !active.is_spent())
    }
}

/// The one fault of a request. It counts when it acts. Until then, only a request that has
/// its byte keeps it from the others.
pub struct Chosen {
    host: Arc<Host>,
    life: Life,
    number: u64,
    effect: Effect,
    retry_after_seconds: Option<u32>,
    gate: Option<watch::Receiver<()>>,
    mark: Mark,
    is_under_way: bool,
}

impl Chosen {
    pub fn new(
        host: &Arc<Host>,
        life: &Life,
        (operation, target): (&str, Target),
        mark: &Mark,
    ) -> Option<Self> {
        let mut world = host.enter(life)?;
        let active = world.faults.choose(operation, target)?;
        Some(Self {
            host: Arc::clone(host),
            life: life.clone(),
            number: active.number,
            effect: active.fault.effect,
            retry_after_seconds: active.fault.retry_after_seconds,
            gate: None,
            mark: Arc::clone(mark),
            is_under_way: false,
        })
    }

    /// Whether it does something now, or at one of the bytes that come now.
    fn starts(&mut self, moment: Moment) -> bool {
        if !self.effect.acts(moment) {
            return false;
        }
        let Some(mut world) = self.host.enter(&self.life) else {
            return false;
        };
        let Some(active) = world.faults.find(self.number).filter(|it| it.is_free()) else {
            return false;
        };
        if self.effect.acts_at_once() {
            active.act();
            let _ = self.mark.set(self.effect);
            if matches!(self.effect, Effect::Hold | Effect::HoldReply) {
                self.gate = Some(active.gate.subscribe());
            }
        } else {
            active.under_way += 1;
            self.is_under_way = true;
        }
        true
    }

    /// Where the bytes of an upload end too early, if it wants that.
    pub fn end_of_upload(&mut self, length: Option<usize>) -> Option<usize> {
        let Effect::StopUploadAfter(place) = self.effect else {
            return None;
        };
        self.starts(Moment::Upload(length)).then_some(place)
    }

    /// Its byte is here.
    pub fn act(&mut self) {
        if !std::mem::take(&mut self.is_under_way) {
            return;
        }
        let _ = self.mark.set(self.effect);
        if let Some(mut world) = self.host.enter(&self.life)
            && let Some(active) = world.faults.find(self.number)
        {
            active.under_way -= 1;
            active.act();
        }
    }

    async fn released(&mut self) {
        if let Some(mut gate) = self.gate.take() {
            let _ = gate.changed().await;
        }
    }
}

impl Drop for Chosen {
    fn drop(&mut self) {
        if self.is_under_way
            && let Some(mut world) = self.host.enter(&self.life)
            && let Some(active) = world.faults.find(self.number)
        {
            active.under_way -= 1;
        }
    }
}

/// Ends the connection without a reply. Hyper never reads the body of some replies, so only
/// the end of the connection's task is sure to do it. This prints nothing.
pub fn end_connection() -> ! {
    resume_unwind(Box::new("a fault ended this connection"));
}

/// Acts before the request does its work. An error replaces the work.
pub async fn before(fault: &mut Option<Chosen>, operation: &Operation) -> Option<Response<Bytes>> {
    let chosen = fault.as_mut()?;
    if !chosen.starts(Moment::Before) {
        return None;
    }
    chosen.released().await;
    match chosen.effect {
        Effect::FileNotReachable => {
            return Some(error_reply(&ApiError::new(
                503,
                "FILE_NOT_REACHABLE",
                "This file is temporarily unavailable.",
            )));
        }
        Effect::Status(status) => {
            let message = format!("A fault for {} is on", operation.name);
            let mut reply = error_reply(&ApiError::new(status, "PUTEMU_FAULT", message));
            if let Some(seconds) = chosen.retry_after_seconds {
                reply
                    .headers_mut()
                    .insert(header::RETRY_AFTER, seconds.into());
            }
            return Some(reply);
        }
        Effect::DelayMs(time) => sleep(Duration::from_millis(time.into())).await,
        _ => {}
    }
    None
}

/// Acts on the reply of the finished work. `send` does the rest. A fault that finds nothing
/// to do is free for the next request.
pub async fn after(fault: &mut Option<Chosen>, method: &Method, reply: &Response<Bytes>) {
    let has_body = method != Method::HEAD
        && ![StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED].contains(&reply.status());
    let is_open = reply.extensions().get::<Connection>().is_some();
    let length = (!is_open).then(|| if has_body { reply.body().len() } else { 0 });
    let Some(chosen) = fault else {
        return;
    };
    if chosen.starts(Moment::Reply(length)) {
        chosen.released().await;
    } else {
        *fault = None;
    }
}

/// Sends a reply piece by piece, so a fault or a reset can end it.
pub fn send(
    reply: Response<Bytes>,
    updates: Option<Source>,
    fault: Option<Chosen>,
    life: Life,
) -> Response {
    let effect = fault.as_ref().map(|fault| fault.effect);
    if matches!(effect, Some(Effect::LoseReply)) {
        end_connection();
    }
    let (mut parts, bytes) = reply.into_parts();
    if updates.is_none() {
        let length = HeaderValue::from(bytes.len());
        parts.headers.insert(header::CONTENT_LENGTH, length);
    }
    let start = Sending {
        source: updates.unwrap_or(Source::Whole(Some(bytes))),
        ready: Bytes::new(),
        sent: 0,
        fault,
    };
    let pieces = stream::unfold(Some((start, life)), |sending| async move {
        let (mut sending, mut life) = sending?;
        let piece = tokio::select! {
            biased;
            () = life.over() => Err(io::Error::other("putemu ended this reply")),
            piece = sending.next() => piece.transpose()?,
        };
        let next = piece.is_ok().then_some((sending, life));
        Some((piece, next))
    });
    Response::from_parts(parts, Body::from_stream(pieces))
}

/// A reply on its way.
struct Sending {
    source: Source,
    /// Bytes that did not go out so far.
    ready: Bytes,
    sent: usize,
    fault: Option<Chosen>,
}

impl Sending {
    /// The next bytes, nothing after the last ones, or an error when a fault ends it.
    async fn next(&mut self) -> io::Result<Option<Bytes>> {
        let effect = self.fault.as_ref().map(|fault| fault.effect);
        let is_stopped = matches!(
            effect,
            Some(Effect::CutAfter(limit) | Effect::StallAfter(limit)) if self.sent >= limit
        );
        if self.ready.is_empty() && !is_stopped {
            match self.source.more().await {
                Some(bytes) if !bytes.is_empty() => self.ready = bytes,
                _ => return Ok(None),
            }
        }
        let start = self.sent;
        let length = start + self.ready.len();
        let acts = match effect {
            Some(Effect::ChangeByte(place)) => (start..length.min(start + CHUNK)).contains(&place),
            Some(Effect::BytesPerSecond(_)) => true,
            _ => is_stopped,
        };
        if acts && let Some(fault) = &mut self.fault {
            fault.act();
        }
        let end = next_piece(effect, start, length).await;
        let end = end.ok_or_else(|| io::Error::other("putemu ended this reply"))?;
        let mut piece = self.ready.split_to(end - start);
        if let Some(Effect::ChangeByte(place)) = effect
            && (start..end).contains(&place)
        {
            let mut changed = piece.to_vec();
            changed[place - start] = !changed[place - start];
            piece = changed.into();
        }
        self.sent = end;
        Ok(Some(piece))
    }
}

/// Waits for its turn and returns where the next piece ends. `None` ends the connection.
async fn next_piece(effect: Option<Effect>, start: usize, length: usize) -> Option<usize> {
    let end = length.min(start + CHUNK);
    match effect {
        Some(Effect::CutAfter(limit)) if start >= limit => {
            sleep(FLUSH).await;
            None
        }
        Some(Effect::StallAfter(limit)) if start >= limit => pending().await,
        Some(Effect::CutAfter(limit) | Effect::StallAfter(limit)) => Some(end.min(limit)),
        Some(Effect::BytesPerSecond(rate)) => {
            let piece = (rate.get() / 20).max(1);
            sleep(Duration::from_secs_f64(
                f64::from(piece) / f64::from(rate.get()),
            ))
            .await;
            Some(length.min(start + piece as usize))
        }
        _ => Some(end),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    use axum::Router;
    use tokio::net::TcpListener;

    use super::*;
    use crate::server::lock;

    const LIST: (&str, Target) = (
        "files.list",
        Target {
            file: None,
            segment: None,
        },
    );

    fn fault(effect: Effect) -> Fault {
        Fault {
            operation: "files.list".to_owned(),
            file: None,
            segment: None,
            effect,
            retry_after_seconds: None,
            times: None,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_reply_gets_lost_too() {
        for status in [200, 204, 304] {
            let host = Host::for_test();
            lock(&host.world).faults.push(fault(Effect::LoseReply));
            let router = Router::new().fallback(move || async move {
                let life = lock(&host.world).life();
                let mut fault = Chosen::new(&host, &life, LIST, &Mark::default());
                let mut reply = Response::new(Bytes::new());
                *reply.status_mut() = StatusCode::from_u16(status).unwrap();
                after(&mut fault, &Method::GET, &reply).await;
                send(reply, None, fault, life)
            });
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(axum::serve(listener, router).into_future());
            let mut stream = TcpStream::connect(address).unwrap();
            let request = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
            stream.write_all(request).unwrap();
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).unwrap();
            assert_eq!(String::from_utf8(reply).unwrap(), "", "{status}");
        }
    }

    #[test]
    fn only_a_request_with_the_byte_takes_the_fault() {
        let host = Host::for_test();
        let cut = Fault {
            times: Some(1),
            ..fault(Effect::CutAfter(9))
        };
        lock(&host.world).faults.push(cut);
        let life = lock(&host.world).life();
        let choose = || Chosen::new(&host, &life, LIST, &Mark::default());
        let (mut short, mut long, mut later) =
            (choose().unwrap(), choose().unwrap(), choose().unwrap());
        assert!(!short.starts(Moment::Reply(Some(0))));
        assert!(long.starts(Moment::Reply(Some(10))));
        assert!(!later.starts(Moment::Reply(Some(10))));
        drop(long);
        assert!(later.starts(Moment::Reply(Some(10))));
        later.act();
        assert!(choose().is_none());
    }

    #[test]
    fn a_release_counts_every_held_request() {
        let host = Host::for_test();
        lock(&host.world).faults.push(fault(Effect::Hold));
        let life = lock(&host.world).life();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for _ in 0..500 {
            let held: Vec<_> = (0..8)
                .map(|_| {
                    let mark = Mark::default();
                    let mut fault = Chosen::new(&host, &life, LIST, &mark).unwrap();
                    assert!(fault.starts(Moment::Before));
                    let mut gate = fault.gate.take().unwrap();
                    runtime.spawn(async move { gate.changed().await.is_ok() })
                })
                .collect();
            assert_eq!(lock(&host.world).faults.release("files.list"), 8);
            for request in held {
                assert!(runtime.block_on(request).unwrap());
            }
        }
    }
}
