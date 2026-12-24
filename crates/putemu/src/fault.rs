use std::future::pending;
use std::io;
use std::num::NonZeroU32;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, header};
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

#[derive(Debug, Default)]
pub struct Faults(Vec<Active>);

#[derive(Debug)]
struct Active {
    fault: Fault,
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
                active.gate.send_replace(());
                active.gate.receiver_count()
            })
            .sum()
    }

    pub fn list(&self) -> Vec<Value> {
        self.0
            .iter()
            .map(|active| {
                let mut fault = json!(active.fault);
                fault["waiting"] = json!(active.gate.receiver_count());
                fault
            })
            .collect()
    }

    fn remove_spent(&mut self) {
        self.0
            .retain(|active| !active.is_spent() || active.gate.receiver_count() > 0);
    }

    fn claim(&mut self, operation: &str) -> Option<(Effect, Option<watch::Receiver<()>>)> {
        self.remove_spent();
        let active = self
            .0
            .iter_mut()
            .find(|active| !active.is_spent() && active.fault.operation == operation)?;
        if let Some(times) = &mut active.fault.times {
            *times -= 1;
        }
        let effect = active.fault.effect;
        let gate = matches!(effect, Effect::Hold).then(|| active.gate.subscribe());
        Some((effect, gate))
    }
}

/// Acts before the answer of a known operation. `send` does the rest.
pub async fn around(
    host: &Host,
    life: &Life,
    operation: &Operation,
    answer: impl FnOnce() -> Response<Bytes>,
) -> (Response<Bytes>, Option<Effect>) {
    let claimed = host
        .enter(life)
        .and_then(|mut world| world.faults.claim(operation.name));
    let Some((effect, gate)) = claimed else {
        return (answer(), None);
    };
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
    (answer(), Some(effect))
}

/// Sends a reply piece by piece, so a fault or a reset can end it.
pub fn send(reply: Response<Bytes>, effect: Option<Effect>, life: Life) -> Response {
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
        Some(Effect::LoseReply) => None,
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
