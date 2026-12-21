use quorumlens::history::{check, History, Verdict, DEFAULT_BUDGET};
use quorumlens::isolation::isolate;
use serde_json::json;

fn fixture() -> History {
    serde_json::from_value(json!({"schema_version":1,"operations":[
        {"id":1,"call":0,"completion":1,"action":{"op":"put","key":"good","value":"v"},"outcome":{"status":"ok","value":null}},
        {"id":2,"call":2,"completion":3,"action":{"op":"get","key":"good"},"outcome":{"status":"ok","value":"v"}},
        {"id":3,"call":4,"completion":5,"action":{"op":"put","key":"lost","value":"v"},"outcome":{"status":"ok","value":null}},
        {"id":4,"call":6,"completion":7,"action":{"op":"get","key":"lost"},"outcome":{"status":"ok","value":null}}
    ]})).unwrap()
}

#[test]
fn isolates_violation_and_preserves_exact_operations() {
    let history = fixture();
    let result = isolate(&history, DEFAULT_BUDGET).unwrap();
    assert_eq!(result.original.verdict, Verdict::Fail);
    let reduced = result.isolated_history.unwrap();
    assert_eq!(
        serde_json::to_value(&reduced.operations).unwrap(),
        serde_json::to_value(&history.operations[2..]).unwrap()
    );
    assert_eq!(
        check(&reduced, DEFAULT_BUDGET).unwrap().verdict,
        Verdict::Fail
    );
    assert!(result.explored_total <= DEFAULT_BUDGET);
}

#[test]
fn never_removes_a_write_to_manufacture_a_failure() {
    let mut history = fixture();
    history.operations.truncate(2);
    let result = isolate(&history, DEFAULT_BUDGET).unwrap();
    assert_eq!(result.original.verdict, Verdict::Pass);
    assert!(result.isolated_history.is_none());
}

#[test]
fn preserves_unknown_and_rejected_operations_on_selected_key() {
    let mut history = fixture();
    let mut unknown = history.operations[2].clone();
    unknown.id = 5;
    unknown.call = 8;
    unknown.completion = None;
    unknown.outcome = quorumlens::history::Outcome::Unknown;
    let mut rejected = history.operations[2].clone();
    rejected.id = 6;
    rejected.call = 9;
    rejected.completion = Some(10);
    rejected.outcome = quorumlens::history::Outcome::Rejected;
    history.operations.extend([unknown, rejected]);
    let result = isolate(&history, DEFAULT_BUDGET).unwrap();
    assert_eq!(
        serde_json::to_value(result.isolated_history.unwrap().operations).unwrap(),
        serde_json::to_value(&history.operations[2..]).unwrap()
    );
}

#[test]
fn shared_budget_does_not_turn_unknown_into_a_counterexample() {
    let history = fixture();
    let cost = check(&history, DEFAULT_BUDGET).unwrap().explored;
    for budget in 0..=cost {
        let result = isolate(&history, budget).unwrap();
        assert!(result.explored_total <= budget);
        assert!(result.isolated_history.is_none());
        if budget == cost {
            assert_eq!(result.original.verdict, Verdict::Fail);
        }
    }
}

#[test]
fn deterministic_selection_and_single_key_reuse() {
    let mut history = fixture();
    let first = serde_json::to_value(isolate(&history, DEFAULT_BUDGET).unwrap()).unwrap();
    assert_eq!(
        first,
        serde_json::to_value(isolate(&history, DEFAULT_BUDGET).unwrap()).unwrap()
    );
    history.operations.drain(..2);
    let cost = check(&history, DEFAULT_BUDGET).unwrap().explored;
    let result = isolate(&history, cost).unwrap();
    assert!(result.isolated_history.is_some());
    assert_eq!(result.explored_total, cost);
}

#[test]
fn validates_input_and_hard_budget() {
    let mut history = fixture();
    assert!(isolate(&history, DEFAULT_BUDGET + 1).is_err());
    history.operations[1].id = history.operations[0].id;
    assert!(isolate(&history, DEFAULT_BUDGET).is_err());
}

#[test]
fn concurrent_identical_writes_need_one_state_per_subset() {
    for count in 2..=8 {
        let mut history = fixture();
        let mut stale = history.operations.pop().unwrap();
        stale.id = 100;
        let mut write = history.operations.pop().unwrap();
        history.operations.clear();
        for id in 1..=count {
            write.id = id;
            history.operations.push(write.clone());
        }
        history.operations.push(stale);

        // Each subset determines the map. Only the empty subset has no value.
        let cost = 1usize << count;
        let short = isolate(&history, cost - 1).unwrap();
        assert_eq!(short.original.verdict, Verdict::Unknown);
        assert_eq!(short.explored_total, cost - 1);
        assert!(short.isolated_history.is_none());

        let exact = isolate(&history, cost).unwrap();
        assert_eq!(exact.original.verdict, Verdict::Fail);
        assert_eq!(exact.explored_total, cost);
        assert_eq!(exact.isolated_check.unwrap().verdict, Verdict::Fail);
        assert_eq!(
            exact.isolated_history.unwrap().operations.len(),
            count as usize + 1
        );

        history.operations.last_mut().unwrap().outcome = quorumlens::history::Outcome::Ok {
            value: Some("v".into()),
        };
        let legal = isolate(&history, cost).unwrap();
        assert_eq!(legal.original.verdict, Verdict::Pass);
        assert_eq!(legal.original.linearization.last(), Some(&100));
        assert!(legal.isolated_history.is_none());
    }
}
