use std::path::Path;
use std::process::Command;

fn isolate(input: &Path, output: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("isolate")
        .arg(input)
        .arg("--output")
        .arg(output)
        .output()
        .unwrap()
}

#[test]
fn exported_projection_rechecks_and_preserves_ambiguous_operations() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("history.json");
    let output = dir.path().join("projection.json");
    let mut history: serde_json::Value =
        serde_json::from_str(include_str!("../examples/isolation-history.json")).unwrap();
    let selected_key = history["operations"][2]["action"]["key"].clone();
    history["operations"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id":99,"call":100,"completion":null,
            "action":{"op":"put","key":selected_key,"value":"later"},
            "outcome":{"status":"unknown"}
        }));
    let raw = serde_json::to_vec(&history).unwrap();
    std::fs::write(&source, &raw).unwrap();
    let result = isolate(&source, &output);
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let exported = std::fs::read(&output).unwrap();
    assert!(exported.len() <= 256 * 1024);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&exported).unwrap(),
        report["isolated_history"]
    );
    let rechecked = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("check")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(rechecked.status.code(), Some(1));
    assert_eq!(std::fs::read(&source).unwrap(), raw);
    let operations = report["isolated_history"]["operations"].as_array().unwrap();
    let key = &operations[0]["action"]["key"];
    assert_eq!(
        *operations,
        history["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| &op["action"]["key"] == key)
            .cloned()
            .collect::<Vec<_>>()
    );
    assert!(operations.iter().any(|op| op["id"] == 99));
}

#[test]
fn never_overwrites_inputs_existing_files_or_directories() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("private-history.json");
    let raw = include_bytes!("../examples/isolation-history.json");
    std::fs::write(&source, raw).unwrap();
    let existing = dir.path().join("private-output.json");
    std::fs::write(&existing, b"keep").unwrap();
    for output in [&source, &existing, dir.path()] {
        let result = isolate(&source, output);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&result.stderr).contains("private"));
    }
    assert_eq!(std::fs::read(&source).unwrap(), raw);
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
}

#[test]
fn no_projection_or_invalid_input_creates_no_output() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("history.json");
    let output = dir.path().join("projection.json");
    for (raw, code) in [(r#"{"schema_version":1,"operations":[]}"#, 0), ("{}", 2)] {
        std::fs::write(&source, raw).unwrap();
        let result = isolate(&source, &output);
        assert_eq!(result.status.code(), Some(code));
        assert!(!output.exists());
    }
}

#[cfg(unix)]
#[test]
fn export_permissions_and_symlink_nonoverwrite() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("history.json");
    std::fs::write(
        &source,
        include_bytes!("../examples/isolation-history.json"),
    )
    .unwrap();
    let output = dir.path().join("projection.json");
    assert_eq!(isolate(&source, &output).status.code(), Some(1));
    assert_eq!(
        std::fs::metadata(&output).unwrap().permissions().mode() & 0o077,
        0
    );
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert_eq!(isolate(&source, &link).status.code(), Some(2));
}
