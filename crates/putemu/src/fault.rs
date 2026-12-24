use axum::response::Response;
use serde::Deserialize;

use crate::api::ApiError;
use crate::operation::Operation;
use crate::server::{Host, error_reply, lock};

/// Something that goes wrong on purpose, for one operation.
#[derive(Clone, Debug, Deserialize)]
pub struct Fault {
    pub operation: String,
    pub status: u16,
}

/// The one place where faults act: around the answer of a known operation.
pub async fn around(
    host: &Host,
    operation: &Operation,
    answer: impl FnOnce() -> Response,
) -> Response {
    let fault = lock(&host.world)
        .faults
        .iter()
        .find(|fault| fault.operation == operation.name)
        .cloned();
    match fault {
        None => answer(),
        Some(fault) => error_reply(&ApiError::new(
            fault.status,
            "PUTEMU_FAULT",
            format!("A fault for {} is on", operation.name),
        )),
    }
}
