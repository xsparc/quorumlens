#![cfg(not(feature = "simulation"))]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

use quorumlens::history::{History, Outcome};
use quorumlens::network::{Envelope, WireRequest, WireResponse};
use serde_json::json;

fn run(address: &str, input: &std::path::Path, output: &std::path::Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .args(["record", "--address", address, "--workload"])
        .arg(input)
        .arg("--output")
        .arg(output)
        .output()
        .unwrap()
}

#[test]
fn cli_rejects_invalid_workloads_and_existing_outputs_before_any_request() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("workload.json");
    let output = directory.path().join("history.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    for data in [
        "{".to_owned(),
        " ".repeat(16385),
        json!({"schema_version":1,"phases":[[]]}).to_string(),
        json!({"schema_version":1,"phases":[[{"op":"get","key":""}]]}).to_string(),
    ] {
        std::fs::write(&input, data).unwrap();
        let result = run(&address, &input, &output);
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty() && !output.exists());
    }
    std::fs::write(
        &input,
        json!({"schema_version":1,"phases":[[{"op":"put","key":"k","value":"v"}]]}).to_string(),
    )
    .unwrap();
    std::fs::write(&output, b"earlier evidence").unwrap();
    assert_eq!(run(&address, &input, &output).status.code(), Some(2));
    assert_eq!(std::fs::read(&output).unwrap(), b"earlier evidence");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn cli_records_actual_responses_and_checker_consumes_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("workload.json");
    let output = directory.path().join("history.json");
    let workload = json!({"schema_version":1,"phases":[
        [{"op":"put","key":"k","value":"new"}], [{"op":"get","key":"k"}]]})
    .to_string();
    std::fs::write(&input, &workload).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || {
        for (index, value) in [None, Some("new".to_string())].into_iter().enumerate() {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut header = [0; 4];
            stream.read_exact(&mut header).unwrap();
            let mut bytes = vec![0; u32::from_be_bytes(header) as usize];
            assert!(bytes.len() < 1024);
            stream.read_exact(&mut bytes).unwrap();
            let envelope: Envelope = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(envelope.version, 1);
            assert!(matches!(
                (index, envelope.request),
                (0, WireRequest::Put { .. }) | (1, WireRequest::Get { .. })
            ));
            let reply = serde_json::to_vec(&WireResponse::Value { value }).unwrap();
            stream
                .write_all(&(reply.len() as u32).to_be_bytes())
                .unwrap();
            stream.write_all(&reply).unwrap();
        }
    });
    let result = run(&address, &input, &output);
    server.join().unwrap();
    assert_eq!(result.status.code(), Some(0));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap(),
        json!({"recorded":2,"unknown_writes":0,"rejected":0,"checked":false})
    );
    assert_eq!(std::fs::read_to_string(&input).unwrap(), workload);
    let history: History = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert!(matches!(
        history.operations[0].outcome,
        Outcome::PutResult { previous: None }
    ));
    assert!(matches!(&history.operations[1].outcome, Outcome::Ok { value: Some(v) } if v == "new"));
    let checked = Command::new(env!("CARGO_BIN_EXE_quorumlens"))
        .arg("check")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(checked.status.code(), Some(0));
}
