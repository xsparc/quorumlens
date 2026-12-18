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
