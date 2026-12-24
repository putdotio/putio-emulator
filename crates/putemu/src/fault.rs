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
use crate::operation::Operation;
use crate::server::{Host, error_reply};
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
    /// The request does its work, but the client never hears back.
    LoseReply,
    /// The request waits until a test releases it.
    Hold,
}

impl Effect {
    /// Before the reply, or on its bytes. A reply without these bytes stays as it is.
    fn acts(self, reply: Option<usize>) -> bool {
        match (self, reply) {
            (Self::Status(_) | Self::DelayMs(_) | Self::Hold, reply) => reply.is_none(),
            (_, None) => false,
            (Self::LoseReply, Some(_)) => true,
            (Self::BytesPerSecond(_), Some(length)) => length > 0,
            (
                Self::CutAfter(place) | Self::StallAfter(place) | Self::ChangeByte(place),
                Some(length),
            ) => place < length,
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
        if !operations().any(|known| known.name == self.operation) {
            return Err("a fault needs an operation from `putemu operations`");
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

    /// Uses the fault of the operation once, if it has something to do now. `reply` is the
    /// length of the reply, when there is one already.
    fn claim(
        &mut self,
        operation: &str,
        reply: Option<usize>,
    ) -> Option<(Effect, Option<watch::Receiver<()>>)> {
        self.remove_spent();
        let active = self
            .0
            .iter_mut()
            .find(|active| !active.is_spent() && active.fault.operation == operation)?;
        if !active.fault.effect.acts(reply) {
            return None;
        }
        active.acted += 1;
        if let Some(times) = &mut active.fault.times {
            *times -= 1;
        }
        let effect = active.fault.effect;
        let gate = matches!(effect, Effect::Hold).then(|| active.gate.subscribe());
        Some((effect, gate))
    }
}

/// Acts around the answer of a known operation. `send` does the rest.
pub async fn around(
    host: &Host,
    life: &Life,
    operation: &Operation,
    method: &Method,
    answer: impl FnOnce() -> Response<Bytes>,
) -> (Response<Bytes>, Option<Effect>) {
    let claim = |reply| host.enter(life)?.faults.claim(operation.name, reply);
    if let Some((effect, gate)) = claim(None) {
        if let Some(mut gate) = gate {
            let _ = gate.changed().await;
        }
        match effect {
            Effect::Status(status) => {
                let message = format!("A fault for {} is on", operation.name);
                let error = ApiError::new(status, "PUTEMU_FAULT", message);
                return (error_reply(&error), None);
            }
            Effect::DelayMs(time) => sleep(Duration::from_millis(time.into())).await,
            _ => {}
        }
        return (answer(), None);
    }
    let reply = answer();
    let has_body = method != Method::HEAD
        && ![StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED].contains(&reply.status());
    let length = if has_body { reply.body().len() } else { 0 };
    let effect = claim(Some(length)).map(|(effect, _)| effect);
    (reply, effect)
}

/// Sends a reply piece by piece, so a fault or a reset can end it.
pub fn send(reply: Response<Bytes>, effect: Option<Effect>, life: Life) -> Response {
    if matches!(effect, Some(Effect::LoseReply)) {
        // Hyper never reads the body of some replies, so only the end of the connection's
        // task is sure to end the connection. This prints nothing.
        resume_unwind(Box::new("lose_reply"));
    }
    let (mut parts, mut bytes) = reply.into_parts();
    let length = bytes.len();
    parts
        .headers
        .insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if let Some(Effect::ChangeByte(place)) = effect {
        let mut changed = bytes.to_vec();
        if let Some(byte) = changed.get_mut(place) {
            *byte = !*byte;
        }
        bytes = changed.into();
    }
    let pieces = stream::unfold(Some(0), move |sent| {
        let (bytes, mut life) = (bytes.clone(), life.clone());
        async move {
            let start = sent.filter(|sent| *sent < length)?;
            let end = tokio::select! {
                biased;
                () = life.over() => None,
                end = next_piece(effect, start, length) => end,
            };
            Some(match end {
                Some(end) => (Ok(bytes.slice(start..end)), Some(end)),
                None => (Err(io::Error::other("putemu ended this reply")), None),
            })
        }
    });
    Response::from_parts(parts, Body::from_stream(pieces))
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
                send(reply, Some(Effect::LoseReply), Life::new(receiver))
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
                    let mut gate = faults.claim("files.list", None).unwrap().1.unwrap();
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
