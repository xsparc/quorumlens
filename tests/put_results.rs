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
