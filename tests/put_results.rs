use serde_json::json;
use std::process::Command;

#[test]
fn check_and_isolate_retain_observed_put_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.json");
    let isolated = dir.path().join("failure.json");
    let mut input = json!({"schema_version":2,"operations":[{
        "id":1,"call":0,"completion":1,"action":{"op":"put","key":"k","value":"new"},
        "outcome":{"status":"put_result","previous":"unexpected"}
    }]});
    let check = |document: &serde_json::Value| {
        std::fs::write(&path, document.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_quorumlens"))
            .arg("check")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .code()
    };
    std::fs::write(&path, input.to_string()).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("isolate")
        .arg(&path)
        .arg("--output")
        .arg(&isolated)
        .output()
        .unwrap()
        .status;
    assert_eq!(status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(&isolated)
            .unwrap()
            .trim()
            .parse::<serde_json::Value>()
            .unwrap(),
        input
    );
    input["operations"][0]["outcome"]["previous"] = serde_json::Value::Null;
    assert_eq!(check(&input), Some(0));
    input["operations"][0]["outcome"]
        .as_object_mut()
        .unwrap()
        .remove("previous");
    assert_eq!(check(&input), Some(2));
}

#[test]
fn overlapping_writes_and_final_read_match_the_two_serial_orders() {
    use quorumlens::history::{check, History, Verdict, DEFAULT_BUDGET};

    // Two overlapping writes to an empty key can serialize as A,B or B,A.
    // Vary both replies and the later read independently, including stale values.
    let mut accepted = 0;
    for first in [None, Some("a"), Some("b"), Some("stale")] {
        for second in [None, Some("a"), Some("b"), Some("stale")] {
            for read in [None, Some("a"), Some("b"), Some("stale")] {
                let document = json!({"schema_version":2,"operations":[
                    {"id":1,"call":0,"completion":3,
                     "action":{"op":"put","key":"k","value":"a"},
                     "outcome":{"status":"put_result","previous":first}},
                    {"id":2,"call":1,"completion":2,
                     "action":{"op":"put","key":"k","value":"b"},
                     "outcome":{"status":"put_result","previous":second}},
                    {"id":3,"call":4,"completion":5,
                     "action":{"op":"get","key":"k"},
                     "outcome":{"status":"ok","value":read}}
                ]});
                let mut history: History = serde_json::from_value(document).unwrap();
                let order = match (first, second, read) {
                    (None, Some("a"), Some("b")) => vec![1, 2, 3],
                    (Some("b"), None, Some("a")) => vec![2, 1, 3],
                    _ => Vec::new(),
                };
                for _ in 0..2 {
                    let result = check(&history, DEFAULT_BUDGET).unwrap();
                    if order.is_empty() {
                        assert_eq!(result.verdict, Verdict::Fail);
                    } else {
                        accepted += 1;
                        assert_eq!(result.verdict, Verdict::Pass);
                        assert_eq!(result.linearization, order);
                    }
                    history.operations.reverse();
                }
            }
        }
    }
    assert_eq!(accepted, 4);
}

#[test]
fn pending_writes_only_consume_budget_when_the_key_can_be_observed() {
    use quorumlens::history::{check, Action, History, Operation, Outcome, Verdict};

    let mut history = History {
        schema_version: 2,
        operations: (0..23)
            .map(|id| Operation {
                id,
                call: 0,
                completion: None,
                action: Action::Put {
                    key: format!("noise{id}"),
                    value: "old".into(),
                },
                outcome: Outcome::Unknown,
            })
            .collect(),
    };
    history.operations.push(Operation {
        id: 99,
        call: 1,
        completion: Some(2),
        action: Action::Put {
            key: "account".into(),
            value: "new".into(),
        },
        outcome: Outcome::PutResult {
            previous: Some("old".into()),
        },
    });
    let failure = check(&history, 1).unwrap();
    assert_eq!(failure.verdict, Verdict::Fail);
    assert_eq!(failure.explored, 1);
    assert_eq!(check(&history, 0).unwrap().verdict, Verdict::Unknown);
    history.operations[7].action = Action::Put {
        key: "account".into(),
        value: "old".into(),
    };
    assert_eq!(check(&history, 2).unwrap().linearization, [7, 99]);
    history.schema_version = 1;
    history.operations[23].action = Action::Get {
        key: "account".into(),
    };
    history.operations[23].outcome = Outcome::Ok {
        value: Some("old".into()),
    };
    assert_eq!(check(&history, 2).unwrap().linearization, [7, 99]);
    history.operations[0].completion = Some(1);
    assert!(check(&history, 2).is_err());
}
