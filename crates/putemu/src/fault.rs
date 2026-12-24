use std::future::pending;
use std::io;
use std::num::NonZeroU32;
use std::panic::resume_unwind;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::sleep;

use crate::api::ApiError;
use crate::area::operations;
use crate::area::updates::Connection;
use crate::operation::Operation;
use crate::server::{Host, error_reply};
use crate::updates::Source;
use crate::world::Life;

const CHUNK: usize = 64 * 1024;
/// Lets the bytes before a cut leave this machine first.
const FLUSH: Duration = Duration::from_millis(50);

/// Something that goes wrong on purpose, for one operation.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub operation: String,
    pub effect: Effect,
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
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Status(u16),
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
            (Self::Status(_) | Self::DelayMs(_) | Self::Hold, Moment::Before)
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
}

#[derive(Debug, Default)]
pub struct Faults(Vec<Active>);

#[derive(Debug)]
struct Active {
    fault: Fault,
    /// How many requests it changed.
    acted: u64,
    /// Held requests listen here. A release sends, and without a sender they go on.
    gate: watch::Sender<()>,
}

impl Fault {
    pub fn check(&self) -> Result<(), &'static str> {
        let operation = operations()
            .find(|known| known.name == self.operation)
            .ok_or("a fault needs an operation from `putemu operations`")?;
        if matches!(self.effect, Effect::StopUploadAfter(_)) && !operation.is_upload() {
            return Err("only an upload can stop on its way");
        }
        if matches!(self.effect, Effect::Status(status) if !(400..600).contains(&status)) {
            return Err("the status of a fault is from 400 to 599");
        }
        Ok(())
    }
}

impl Active {
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            acted: 0,
            gate: watch::Sender::new(()),
        }
    }

    fn is_spent(&self) -> bool {
        self.fault.times == Some(0)
    }
}

impl Faults {
    /// The faults have passed their check.
    pub fn new(faults: &[Fault]) -> Self {
        Self(faults.iter().cloned().map(Active::new).collect())
    }

    /// Replaces the fault that the operation has. A request that it holds stays held.
    pub fn add(&mut self, fault: Fault) -> Result<(), &'static str> {
        fault.check()?;
        for active in &mut self.0 {
            if active.fault.operation == fault.operation {
                active.fault.times = Some(0);
            }
        }
        self.remove_spent();
        self.0.push(Active::new(fault));
        Ok(())
    }

    /// Held requests go on.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Lets the held requests go on and says how many there were.
    pub fn release(&self, operation: &str) -> usize {
        self.0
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
        self.0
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
        self.0
            .retain(|active| !active.is_spent() || active.gate.receiver_count() > 0);
    }

    /// Uses the fault of the operation once, if it has something to do now.
    fn claim(
        &mut self,
        operation: &str,
        moment: Moment,
    ) -> Option<(Effect, Option<watch::Receiver<()>>)> {
        self.remove_spent();
        let active = self
            .0
            .iter_mut()
            .find(|active| !active.is_spent() && active.fault.operation == operation)?;
        if !active.fault.effect.acts(moment) {
            return None;
        }
        active.acted += 1;
        if let Some(times) = &mut active.fault.times {
            *times -= 1;
        }
        let effect = active.fault.effect;
        let gate =
            matches!(effect, Effect::Hold | Effect::HoldReply).then(|| active.gate.subscribe());
        Some((effect, gate))
    }

    /// Where the bytes of an upload end too early, if a fault wants that.
    pub fn end_of_upload(&mut self, operation: &str, length: Option<usize>) -> Option<usize> {
        match self.claim(operation, Moment::Upload(length))? {
            (Effect::StopUploadAfter(place), _) => Some(place),
            _ => None,
        }
    }
}

/// Ends the connection without a reply. Hyper never reads the body of some replies, so only
/// the end of the connection's task is sure to do it. This prints nothing.
pub fn end_connection() -> ! {
    resume_unwind(Box::new("a fault ended this connection"));
}

/// Acts around the answer of a known operation. `send` does the rest. There is no answer
/// when the client left.
pub async fn around(
    host: &Host,
    life: &Life,
    operation: &Operation,
    method: &Method,
    answer: impl Future<Output = Option<Response<Bytes>>>,
) -> Option<(Response<Bytes>, Option<Effect>)> {
    let claim = |moment| host.enter(life)?.faults.claim(operation.name, moment);
    if let Some((effect, gate)) = claim(Moment::Before) {
        if let Some(mut gate) = gate {
            let _ = gate.changed().await;
        }
        match effect {
            Effect::Status(status) => {
                let message = format!("A fault for {} is on", operation.name);
                let error = ApiError::new(status, "PUTEMU_FAULT", message);
                return Some((error_reply(&error), None));
            }
            Effect::DelayMs(time) => sleep(Duration::from_millis(time.into())).await,
            _ => {}
        }
        return Some((answer.await?, None));
    }
    let reply = answer.await?;
    let has_body = method != Method::HEAD
        && ![StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED].contains(&reply.status());
    let is_open = reply.extensions().get::<Connection>().is_some();
    let length = (!is_open).then(|| if has_body { reply.body().len() } else { 0 });
    let Some((effect, gate)) = claim(Moment::Reply(length)) else {
        return Some((reply, None));
    };
    if let Some(mut gate) = gate {
        let _ = gate.changed().await;
    }
    Some((reply, Some(effect)))
}

/// Sends a reply piece by piece, so a fault or a reset can end it.
pub fn send(
    reply: Response<Bytes>,
    updates: Option<Source>,
    effect: Option<Effect>,
    life: Life,
) -> Response {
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
        effect,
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
    effect: Option<Effect>,
}

impl Sending {
    /// The next bytes, nothing after the last ones, or an error when a fault ends it.
    async fn next(&mut self) -> io::Result<Option<Bytes>> {
        let is_stopped = matches!(
            self.effect,
            Some(Effect::CutAfter(limit) | Effect::StallAfter(limit)) if self.sent >= limit
        );
        if self.ready.is_empty() && !is_stopped {
            match self.source.more().await {
                Some(bytes) if !bytes.is_empty() => self.ready = bytes,
                _ => return Ok(None),
            }
        }
        let start = self.sent;
        let end = next_piece(self.effect, start, start + self.ready.len()).await;
        let end = end.ok_or_else(|| io::Error::other("putemu ended this reply"))?;
        let mut piece = self.ready.split_to(end - start);
        if let Some(Effect::ChangeByte(place)) = self.effect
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

    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_reply_gets_lost_too() {
        for status in [200, 204, 304] {
            let life = watch::Sender::new(());
            let receiver = life.subscribe();
            let router = Router::new().fallback(move || async move {
                let mut reply = Response::new(Bytes::new());
                *reply.status_mut() = StatusCode::from_u16(status).unwrap();
                send(reply, None, Some(Effect::LoseReply), Life::new(receiver))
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
    fn a_release_counts_every_held_request() {
        let fault = Fault {
            operation: "files.list".to_owned(),
            effect: Effect::Hold,
            times: None,
        };
        let mut faults = Faults::new(&[fault]);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        for _ in 0..500 {
            let held: Vec<_> = (0..8)
                .map(|_| {
                    let mut gate = faults
                        .claim("files.list", Moment::Before)
                        .unwrap()
                        .1
                        .unwrap();
                    runtime.spawn(async move { gate.changed().await.is_ok() })
                })
                .collect();
            assert_eq!(faults.release("files.list"), 8);
            for request in held {
                assert!(runtime.block_on(request).unwrap());
            }
        }
    }
}
