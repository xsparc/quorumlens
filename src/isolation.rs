//! Isolate a failing key without deleting causally relevant same-key operations.
use std::collections::BTreeSet;

use serde::Serialize;

use crate::history::{check, Action, CheckResult, History, Operation, Verdict};

#[derive(Debug, Serialize)]
pub struct IsolationResult {
    pub schema_version: u32,
    pub original: CheckResult,
    pub isolated_history: Option<History>,
    pub isolated_check: Option<CheckResult>,
    pub explored_total: usize,
    pub reason: String,
}

fn key(operation: &Operation) -> &str {
    match &operation.action {
        Action::Put { key, .. } | Action::Get { key } => key,
    }
}

/// Check the original first, then whole-key projections in lexical key order.
/// All searches share one budget. A projection retains IDs, event boundaries,
/// outcomes and every operation for its key, including pending/rejected writes.
/// This is not a shortest counterexample or a replay of the original execution.
pub fn isolate(history: &History, budget: usize) -> Result<IsolationResult, String> {
    let original = check(history, budget)?;
    let mut result = IsolationResult {
        schema_version: 1,
        explored_total: original.explored,
        original,
        isolated_history: None,
        isolated_check: None,
        reason: "original history has no proven violation".into(),
    };
    if result.original.verdict != Verdict::Fail {
        return Ok(result);
    }
    let keys: BTreeSet<_> = history.operations.iter().map(key).collect();
    for selected in keys {
        let projection = History {
            schema_version: history.schema_version,
            operations: history
                .operations
                .iter()
                .filter(|op| key(op) == selected)
                .cloned()
                .collect(),
        };
        let checked = if projection.operations.len() == history.operations.len() {
            // This exact history was already checked; do not charge it twice.
            result.original.clone()
        } else {
            let checked = check(&projection, budget - result.explored_total)?;
            result.explored_total += checked.explored;
            checked
        };
        if checked.verdict == Verdict::Fail {
            result.isolated_history = Some(projection);
            result.isolated_check = Some(checked);
            result.reason = "confirmed failing whole-key projection; not operation-minimal".into();
            return Ok(result);
        }
    }
    result.reason =
        "original violation confirmed; no failing key isolated within the shared budget".into();
    Ok(result)
}
