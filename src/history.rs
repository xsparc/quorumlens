//! Bounded reference checker, independent of the service and Raft state.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

pub const MAX_OPERATIONS: usize = 24;
pub const DEFAULT_BUDGET: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    pub schema_version: u32,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: u64,
    pub call: u64,
    /// Unknown writes have no response boundary: a timeout does not abort a write.
    pub completion: Option<u64>,
    pub action: Action,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Put { key: String, value: String },
    Get { key: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Ok {
        value: Option<String>,
    },
    /// A v2 put response that explicitly reports the value before the write.
    PutResult {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        previous: Option<String>,
    },
    Unknown,
    /// Only use when the service guarantees the operation had no effect.
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckResult {
    pub verdict: Verdict,
    pub explored: usize,
    pub linearization: Vec<u64>,
    pub reason: String,
}

impl History {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.schema_version, 1 | 2) {
            return Err("unsupported history schema".into());
        }
        if self.operations.len() > MAX_OPERATIONS {
            return Err(format!("history exceeds {MAX_OPERATIONS} operations"));
        }
        let mut ids = HashSet::new();
        for op in &self.operations {
            if !ids.insert(op.id) {
                return Err("duplicate operation id".into());
            }
            let key = match &op.action {
                Action::Put { key, value } => {
                    if value.len() > 4096 {
                        return Err("history value exceeds 4096 bytes".into());
                    }
                    key
                }
                Action::Get { key } => key,
            };
            if key.is_empty() || key.len() > 256 {
                return Err("history key must contain 1..256 bytes".into());
            }
            match &op.outcome {
                Outcome::PutResult { previous } => {
                    if self.schema_version != 2 || !matches!(op.action, Action::Put { .. }) {
                        return Err("put_result requires a version 2 put".into());
                    }
                    if op.completion.is_none_or(|end| end <= op.call)
                        || previous.as_ref().is_some_and(|value| value.len() > 4096)
                    {
                        return Err("invalid put response or completion boundary".into());
                    }
                }
                Outcome::Unknown => {
                    if !matches!(op.action, Action::Put { .. }) || op.completion.is_some() {
                        return Err("unknown requires a put without completion".into());
                    }
                }
                Outcome::Ok { value } => {
                    if op.completion.is_none_or(|end| end <= op.call) {
                        return Err("completed operation needs a later response boundary".into());
                    }
                    if value.as_ref().is_some_and(|v| v.len() > 4096) {
                        return Err("history result exceeds 4096 bytes".into());
                    }
                    if matches!(op.action, Action::Put { .. }) && value.is_some() {
                        return Err("put acknowledgement must have null value".into());
                    }
                }
                Outcome::Rejected => {
                    if op.completion.is_none_or(|end| end <= op.call) {
                        return Err("rejected operation needs a later response boundary".into());
                    }
                }
            }
        }
        Ok(())
    }
}

// Intern values once so the search budget also bounds memory. No payload
// strings are cloned into the explored-state cache.
type State = Vec<Option<u16>>;
type Memo = HashSet<(u32, State)>;

struct IndexedOperation {
    id: u64,
    key: usize,
    value: Option<u16>,
    put: bool,
    /// Some(None) requires an absent key. None places no read constraint.
    expected: Option<Option<u16>>,
}

struct Search {
    ops: Vec<IndexedOperation>,
    required: u32,
    predecessors: Vec<u32>,
    budget: usize,
    explored: usize,
    exhausted: bool,
    dead: Memo,
}

impl Search {
    fn visit(&mut self, done: u32, state: &State, path: &mut Vec<u64>) -> bool {
        if done & self.required == self.required {
            return true;
        }
        let memo_key = (done, state.clone());
        if self.dead.contains(&memo_key) {
            return false;
        }
        // A previously disproven state requires no new expansion. Only a
        // cache miss can exhaust the remaining search budget.
        if self.explored >= self.budget {
            self.exhausted = true;
            return false;
        }
        self.explored += 1;
        for i in 0..self.ops.len() {
            let bit = 1u32 << i;
            if done & bit != 0 || self.predecessors[i] & !done != 0 {
                continue;
            }
            let op = &self.ops[i];
            let id = op.id;
            if op
                .expected
                .is_some_and(|expected| state[op.key] != expected)
            {
                continue;
            }
            let mut next = state.clone();
            if op.put {
                next[op.key] = op.value;
            }
            path.push(id);
            if self.visit(done | bit, &next, path) {
                return true;
            }
            path.pop();
            if self.exhausted {
                return false;
            }
        }
        self.dead.insert(memo_key);
        false
    }
}

/// Check histories starting from an empty map. A pass concerns only this finite
/// history, not all executions. No service internals are consulted.
pub fn check(history: &History, budget: usize) -> Result<CheckResult, String> {
    history.validate()?;
    if budget > DEFAULT_BUDGET {
        return Err("analysis budget exceeds hard limit".into());
    }
    // A pending write has no response, so it cannot be a predecessor.
    // On an unobserved key, removing it preserves every required response.
    // Conversely any reduced witness is legal with those writes left pending.
    let observed: HashSet<_> = history
        .operations
        .iter()
        .filter_map(|op| match (&op.action, &op.outcome) {
            (Action::Get { key }, Outcome::Ok { .. })
            | (Action::Put { key, .. }, Outcome::PutResult { .. }) => Some(key),
            _ => None,
        })
        .collect();
    let ops: Vec<_> = history
        .operations
        .iter()
        .filter(|op| match (&op.action, &op.outcome) {
            (_, Outcome::Rejected) => false,
            (Action::Put { key, .. }, Outcome::Unknown) => observed.contains(key),
            _ => true,
        })
        .collect();
    let required = ops.iter().enumerate().fold(0, |mask, (i, op)| {
        if matches!(op.outcome, Outcome::Ok { .. } | Outcome::PutResult { .. }) {
            mask | (1 << i)
        } else {
            mask
        }
    });
    let predecessors = ops
        .iter()
        .map(|op| {
            ops.iter().enumerate().fold(0, |mask, (i, previous)| {
                if previous.completion.is_some_and(|end| end < op.call) {
                    mask | (1 << i)
                } else {
                    mask
                }
            })
        })
        .collect();
    let mut keys = BTreeMap::new();
    let mut values = BTreeMap::new();
    let indexed = ops
        .iter()
        .map(|op| {
            let (key, value, put) = match (&op.action, &op.outcome) {
                (Action::Put { key, value }, _) => (key.as_str(), Some(value.as_str()), true),
                (Action::Get { key }, Outcome::Ok { value }) => {
                    (key.as_str(), value.as_deref(), false)
                }
                _ => unreachable!("validated operations"),
            };
            let key_count = keys.len();
            let key = *keys.entry(key).or_insert(key_count);
            let mut intern = |v| {
                let value_count = values.len() as u16;
                *values.entry(v).or_insert(value_count)
            };
            let value = value.map(&mut intern);
            let expected = match &op.outcome {
                Outcome::PutResult { previous } => Some(previous.as_deref().map(intern)),
                Outcome::Ok { .. } if !put => Some(value),
                _ => None,
            };
            IndexedOperation {
                id: op.id,
                key,
                value,
                put,
                expected,
            }
        })
        .collect();
    let mut search = Search {
        ops: indexed,
        required,
        predecessors,
        budget,
        explored: 0,
        exhausted: false,
        dead: HashSet::new(),
    };
    let mut path = vec![];
    let passed = search.visit(0, &vec![None; keys.len()], &mut path);
    let (verdict, reason) = if passed {
        (
            Verdict::Pass,
            "a legal sequential explanation exists for this history",
        )
    } else if search.exhausted {
        (
            Verdict::Unknown,
            "analysis budget exhausted; no correctness conclusion",
        )
    } else {
        (
            Verdict::Fail,
            "no legal sequential explanation preserves observed response order",
        )
    };
    Ok(CheckResult {
        verdict,
        explored: search.explored,
        linearization: path,
        reason: reason.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(id: u64, call: u64, completion: Option<u64>, value: &str) -> Operation {
        Operation {
            id,
            call,
            completion,
            action: Action::Put {
                key: "k".into(),
                value: value.into(),
            },
            outcome: if completion.is_some() {
                Outcome::Ok { value: None }
            } else {
                Outcome::Unknown
            },
        }
    }
    fn get(id: u64, call: u64, completion: u64, value: Option<&str>) -> Operation {
        Operation {
            id,
            call,
            completion: Some(completion),
            action: Action::Get { key: "k".into() },
            outcome: Outcome::Ok {
                value: value.map(str::to_owned),
            },
        }
    }
    fn verdict(operations: Vec<Operation>) -> Verdict {
        check(
            &History {
                schema_version: 1,
                operations,
            },
            DEFAULT_BUDGET,
        )
        .unwrap()
        .verdict
    }
    #[test]
    fn lost_acknowledged_write_fails() {
        assert_eq!(
            verdict(vec![put(1, 0, Some(1), "v"), get(2, 2, 3, None)]),
            Verdict::Fail
        );
    }
    #[test]
    fn concurrent_read_may_precede_write() {
        assert_eq!(
            verdict(vec![put(1, 0, Some(3), "v"), get(2, 1, 2, None)]),
            Verdict::Pass
        );
    }
    #[test]
    fn unknown_write_can_take_effect_or_remain_absent() {
        for observed in [None, Some("v")] {
            assert_eq!(
                verdict(vec![put(1, 0, None, "v"), get(2, 2, 3, observed)]),
                Verdict::Pass
            );
        }
    }

    #[test]
    fn previous_value_constrains_pending_writes_and_concurrent_order() {
        let mut first = put(1, 0, Some(4), "a");
        first.outcome = Outcome::PutResult {
            previous: Some("b".into()),
        };
        let mut other = put(2, 1, Some(3), "b");
        other.outcome = Outcome::PutResult { previous: None };
        let mut h = History {
            schema_version: 2,
            operations: vec![first, other],
        };
        let result = check(&h, DEFAULT_BUDGET).unwrap();
        assert_eq!(result.linearization, [2, 1]);
        h.operations[1] = put(2, 1, None, "b");
        assert_eq!(check(&h, DEFAULT_BUDGET).unwrap().verdict, Verdict::Pass);
        h.operations[1].call = 5;
        assert_eq!(check(&h, DEFAULT_BUDGET).unwrap().verdict, Verdict::Fail);
        h.schema_version = 1;
        assert!(h.validate().is_err());
    }
    #[test]
    fn unknown_future_write_cannot_explain_past_read() {
        assert_eq!(
            verdict(vec![get(1, 0, 1, Some("v")), put(2, 2, None, "v")]),
            Verdict::Fail
        );
    }
    #[test]
    fn conflicting_reads_need_a_write_between_them() {
        assert_eq!(
            verdict(vec![
                put(1, 0, Some(1), "a"),
                put(2, 0, Some(1), "b"),
                get(3, 2, 3, Some("a")),
                get(4, 4, 5, Some("b"))
            ]),
            Verdict::Fail
        );
    }
    #[test]
    fn bounded_search_reports_unknown() {
        let h = History {
            schema_version: 1,
            operations: vec![put(1, 0, Some(1), "v")],
        };
        assert_eq!(check(&h, 0).unwrap().verdict, Verdict::Unknown);
    }
    #[test]
    fn malformed_or_duplicate_operations_rejected() {
        let h = History {
            schema_version: 1,
            operations: vec![put(1, 0, Some(1), "v"), put(1, 2, Some(3), "a")],
        };
        assert!(check(&h, 100).is_err());
        let mut p = put(1, 2, None, "v");
        p.completion = Some(3);
        assert!(check(
            &History {
                schema_version: 1,
                operations: vec![p]
            },
            100
        )
        .is_err());
    }
}
