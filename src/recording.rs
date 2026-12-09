//! Bounded native workload execution; observations are not consistency verdicts.
use std::net::SocketAddr;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::history::{Action, History, Operation, Outcome};

pub const MAX_WORKLOAD_BYTES: usize = 16 * 1024;
pub const MAX_RECORDED_OPERATIONS: usize = 8;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    pub schema_version: u32,
    pub phases: Vec<Vec<Action>>,
}

impl Workload {
    pub fn validate(&self) -> Result<()> {
        let count: usize = self.phases.iter().map(Vec::len).sum();
        if self.schema_version != 1
            || self.phases.is_empty()
            || count > MAX_RECORDED_OPERATIONS
            || self
                .phases
                .iter()
                .any(|phase| phase.is_empty() || phase.len() > 4)
            || serde_json::to_vec(self)?.len() > MAX_WORKLOAD_BYTES
        {
            bail!("invalid_workload_bounds");
        }
        // Reuse the independent history schema's key/value admission limits.
        let history = History {
            schema_version: 2,
            operations: self
                .phases
                .iter()
                .flatten()
                .enumerate()
                .map(|(i, action)| Operation {
                    id: i as u64,
                    call: 0,
                    completion: Some(1),
                    action: action.clone(),
                    outcome: Outcome::Rejected,
                })
                .collect(),
        };
        history.validate().map_err(anyhow::Error::msg)
    }
}

#[cfg(not(feature = "simulation"))]
async fn observe(
    address: SocketAddr,
    id: u64,
    action: Action,
    clock: std::sync::Arc<std::sync::atomic::AtomicU64>,
) -> Result<Operation> {
    use crate::network::{request, WireRequest, WireResponse};
    use std::sync::atomic::Ordering;
    let message = match &action {
        Action::Put { key, value } => WireRequest::Put {
            key: key.clone(),
            value: value.clone(),
        },
        Action::Get { key } => WireRequest::Get { key: key.clone() },
    };
    let call = clock.fetch_add(1, Ordering::SeqCst);
    let response = request(address, message).await;
    let end = clock.fetch_add(1, Ordering::SeqCst);
    let outcome = match response {
        Ok(WireResponse::Value { value }) => {
            if value.as_ref().is_some_and(|v| v.len() > 4096) {
                bail!("invalid_recorded_value");
            }
            match action {
                Action::Put { .. } => Outcome::PutResult { previous: value },
                Action::Get { .. } => Outcome::Ok { value },
            }
        }
        Ok(WireResponse::Error { code, .. })
            if matches!(action, Action::Put { .. })
                && matches!(
                    code.as_str(),
                    "key_size" | "value_size" | "storage_capacity"
                ) =>
        {
            Outcome::Rejected
        }
        Ok(WireResponse::Error { .. }) | Err(_) => match action {
            Action::Put { .. } => Outcome::Unknown,
            Action::Get { .. } => Outcome::Rejected,
        },
        Ok(_) => bail!("unexpected_client_response"),
    };
    let completion = if matches!(outcome, Outcome::Unknown) {
        None
    } else {
        Some(end)
    };
    Ok(Operation {
        id,
        call,
        completion,
        action,
        outcome,
    })
}

/// Execute each action once, preserving uncertain writes. No checker is run here.
#[cfg(not(feature = "simulation"))]
pub async fn record(address: SocketAddr, workload: &Workload) -> Result<History> {
    use std::sync::{atomic::AtomicU64, Arc};
    workload.validate()?;
    crate::network::validate_address(address)?;
    let clock = Arc::new(AtomicU64::new(0));
    let mut operations = Vec::new();
    let mut next_id = 1;
    for phase in &workload.phases {
        let mut tasks = tokio::task::JoinSet::new();
        for action in phase {
            tasks.spawn(observe(address, next_id, action.clone(), clock.clone()));
            next_id += 1;
        }
        // Drain the whole phase even after an invalid response: dropping JoinSet
        // early would abandon client observations of already-submitted writes.
        let mut first_error = None;
        while let Some(result) = tasks.join_next().await {
            match result {
                Ok(Ok(operation)) => operations.push(operation),
                Ok(Err(error)) => {
                    first_error.get_or_insert(error);
                }
                Err(error) => {
                    first_error.get_or_insert(error.into());
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
    }
    operations.sort_by_key(|operation| operation.id);
    let history = History {
        schema_version: 2,
        operations,
    };
    history.validate().map_err(anyhow::Error::msg)?;
    if serde_json::to_vec(&history)?.len() + 1 > 256 * 1024 {
        bail!("recorded_history_too_large");
    }
    Ok(history)
}

#[cfg(feature = "simulation")]
pub async fn record(_address: SocketAddr, _workload: &Workload) -> Result<History> {
    bail!("native_recording_requires_build_without_simulation")
}
