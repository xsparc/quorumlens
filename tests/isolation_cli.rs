use std::process::Command;

#[test]
fn cli_emits_checkable_projection_and_rejects_malformed_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.json");
    std::fs::write(&path, r#"{"schema_version":1,"operations":[{"id":1,"call":0,"completion":1,"action":{"op":"get","key":"missing"},"outcome":{"status":"ok","value":"v"}}]}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("isolate")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    std::fs::write(
        &path,
        serde_json::to_vec(&result["isolated_history"]).unwrap(),
    )
    .unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("check")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(checked.status.code(), Some(1));
    std::fs::write(&path, "{}").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("isolate")
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
}
