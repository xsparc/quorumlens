#![cfg(not(feature = "simulation"))]

use std::collections::BTreeMap;
use std::net::TcpListener as ReservedListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use quorumlens::history::{check, Action, Outcome, Verdict, DEFAULT_BUDGET};
use quorumlens::network::{read_frame, request, write_frame, Envelope, WireRequest, WireResponse};
use quorumlens::recording::{record, Workload};
use quorumlens::service::{start_node, NodeConfig};
use quorumlens::types::Node;

fn put(value: &str) -> Action {
    Action::Put {
        key: "recorded".into(),
        value: value.into(),
    }
}
fn get() -> Action {
    Action::Get {
        key: "recorded".into(),
    }
}

#[test]
fn workload_limits_and_schema_reject_before_execution() {
    for phases in [
        vec![],
        vec![vec![]],
        vec![vec![get(); 5]],
        vec![vec![get(); 3]; 3],
    ] {
        assert!(Workload {
            schema_version: 1,
            phases
        }
        .validate()
        .is_err());
    }
    assert!(Workload {
        schema_version: 2,
        phases: vec![vec![get()]]
    }
    .validate()
    .is_err());
    assert!(Workload {
        schema_version: 1,
        phases: vec![vec![Action::Get { key: String::new() }]]
    }
    .validate()
    .is_err());
    assert!(Workload {
        schema_version: 1,
        phases: vec![vec![put(&"x".repeat(4097))]]
    }
    .validate()
    .is_err());
    // Escaped controls consume the serialized-byte budget even with valid strings.
    assert!(Workload {
        schema_version: 1,
        phases: vec![vec![put(&"\n".repeat(4096)); 4]]
    }
    .validate()
    .is_err());
    assert!(
        serde_json::from_str::<Workload>(r#"{"schema_version":1,"phases":[],"retry":true}"#)
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_three_node_history_rechecks_actual_previous_values_and_phase_order() {
    let directory = tempfile::tempdir().unwrap();
    let reserved: Vec<_> = (0..3)
        .map(|_| ReservedListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let addresses: Vec<_> = reserved.iter().map(|s| s.local_addr().unwrap()).collect();
    let peers: BTreeMap<_, _> = addresses
        .iter()
        .enumerate()
        .map(|(i, address)| {
            (
                i as u64 + 1,
                Node {
                    addr: address.to_string(),
                },
            )
        })
        .collect();
    let mut nodes = Vec::new();
    for (i, listener) in reserved.into_iter().enumerate() {
        drop(listener);
        nodes.push(
            start_node(NodeConfig {
                id: i as u64 + 1,
                listen: addresses[i],
                peers: peers.clone(),
                data_dir: directory.path().join(format!("node-{i}")),
            })
            .await
            .unwrap(),
        );
    }
    assert!(matches!(
        request(addresses[0], WireRequest::Init).await.unwrap(),
        WireResponse::Ok
    ));
    let leader = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let metrics: Vec<_> = nodes
                .iter()
                .map(|n| n.raft.metrics().borrow().clone())
                .collect();
            if let Some(id) = metrics[0].current_leader {
                if metrics.iter().all(|m| {
                    m.current_leader == Some(id)
                        && m.last_applied.is_some()
                        && m.last_applied == metrics[0].last_applied
                }) {
                    break id as usize - 1;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let workload = Workload {
        schema_version: 1,
        phases: vec![vec![put("first")], vec![put("second"), get()], vec![get()]],
    };
    let history = record(addresses[leader], &workload).await.unwrap();
    for node in nodes {
        node.shutdown().await.unwrap();
    }
    assert_eq!(history.schema_version, 2);
    assert_eq!(history.operations.len(), 4);
    assert!(matches!(
        &history.operations[0].outcome,
        Outcome::PutResult { previous: None }
    ));
    assert!(
        matches!(&history.operations[1].outcome, Outcome::PutResult { previous: Some(v) } if v == "first")
    );
    assert!(
        matches!(&history.operations[3].outcome, Outcome::Ok { value: Some(v) } if v == "second")
    );
    assert!(history.operations[0].completion.unwrap() < history.operations[1].call);
    assert!(history.operations[0].completion.unwrap() < history.operations[2].call);
    assert!(history.operations[1].completion.unwrap() < history.operations[3].call);
    assert!(history.operations[2].completion.unwrap() < history.operations[3].call);
    assert_eq!(
        check(&history, DEFAULT_BUDGET).unwrap().verdict,
        Verdict::Pass
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_phase_requests_overlap_and_are_not_retried() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let barrier = Arc::new(tokio::sync::Barrier::new(4));
        let value = Arc::new(Mutex::new(None));
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let barrier = barrier.clone();
            let value = value.clone();
            tasks.spawn(async move {
                let envelope: Envelope = read_frame(&mut stream).await.unwrap();
                let WireRequest::Put { value: next, .. } = envelope.request else {
                    panic!("expected put")
                };
                barrier.wait().await;
                let previous = value.lock().unwrap().replace(next);
                write_frame(&mut stream, &WireResponse::Value { value: previous })
                    .await
                    .unwrap();
            });
        }
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
    });
    let workload = Workload {
        schema_version: 1,
        phases: vec![vec![put("a"), put("b"), put("c"), put("d")]],
    };
    let history = tokio::time::timeout(Duration::from_secs(8), record(address, &workload))
        .await
        .unwrap()
        .unwrap();
    server.await.unwrap();
    let latest_call = history.operations.iter().map(|op| op.call).max().unwrap();
    assert!(history
        .operations
        .iter()
        .all(|op| op.completion.unwrap() > latest_call));
    assert_eq!(
        check(&history, DEFAULT_BUDGET).unwrap().verdict,
        Verdict::Pass
    );
}

#[tokio::test]
async fn disconnected_write_can_take_effect_after_its_missing_response() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut first, _) = listener.accept().await.unwrap();
        let envelope: Envelope = read_frame(&mut first).await.unwrap();
        assert!(matches!(envelope.request, WireRequest::Put { .. }));
        drop(first); // The reply is lost; the operation may still be applied.
        let (mut second, _) = listener.accept().await.unwrap();
        let envelope: Envelope = read_frame(&mut second).await.unwrap();
        assert!(matches!(envelope.request, WireRequest::Get { .. }));
        write_frame(
            &mut second,
            &WireResponse::Value {
                value: Some("late".into()),
            },
        )
        .await
        .unwrap();
    });
    let history = record(
        address,
        &Workload {
            schema_version: 1,
            phases: vec![vec![put("late")], vec![get()]],
        },
    )
    .await
    .unwrap();
    server.await.unwrap();
    assert!(matches!(history.operations[0].outcome, Outcome::Unknown));
    assert_eq!(history.operations[0].completion, None);
    assert_eq!(
        check(&history, DEFAULT_BUDGET).unwrap().verdict,
        Verdict::Pass
    );
}

#[tokio::test]
async fn pre_admission_rejection_is_distinct_from_unknown_write() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for code in ["storage_capacity", "write_unknown", "read_unavailable"] {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _: Envelope = read_frame(&mut stream).await.unwrap();
            write_frame(
                &mut stream,
                &WireResponse::Error {
                    code: code.into(),
                    leader: None,
                },
            )
            .await
            .unwrap();
        }
    });
    let history = record(
        address,
        &Workload {
            schema_version: 1,
            phases: vec![vec![put("a")], vec![put("b")], vec![get()]],
        },
    )
    .await
    .unwrap();
    server.await.unwrap();
    assert!(matches!(history.operations[0].outcome, Outcome::Rejected));
    assert!(matches!(history.operations[1].outcome, Outcome::Unknown));
    assert!(matches!(history.operations[2].outcome, Outcome::Rejected));
    assert!(
        history.operations[0].completion.is_some() && history.operations[2].completion.is_some()
    );
}

#[tokio::test]
async fn malformed_success_drains_current_phase_and_stops_future_phases() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let second_sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sent = second_sent.clone();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _: Envelope = read_frame(&mut stream).await.unwrap();
        let (mut second, _) = listener.accept().await.unwrap();
        let _: Envelope = read_frame(&mut second).await.unwrap();
        write_frame(
            &mut stream,
            &WireResponse::Value {
                value: Some("x".repeat(4097)),
            },
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
        sent.store(true, std::sync::atomic::Ordering::SeqCst);
        write_frame(&mut second, &WireResponse::Value { value: None })
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    });
    assert!(record(
        address,
        &Workload {
            schema_version: 1,
            phases: vec![vec![get(), get()], vec![put("later")]]
        }
    )
    .await
    .is_err());
    assert!(second_sent.load(std::sync::atomic::Ordering::SeqCst));
    server.await.unwrap();
}

#[tokio::test]
async fn an_unknown_write_cannot_explain_a_different_value_after_round_trip() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for i in 0..8 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let envelope: Envelope = read_frame(&mut stream).await.unwrap();
            if i == 0 {
                assert!(matches!(envelope.request, WireRequest::Put { .. }));
                continue;
            }
            assert!(matches!(envelope.request, WireRequest::Get { .. }));
            write_frame(
                &mut stream,
                &WireResponse::Value {
                    value: Some(if i == 7 { "never-written" } else { "recorded" }.into()),
                },
            )
            .await
            .unwrap();
        }
    });
    let mut phases = vec![vec![put("recorded")]];
    phases.extend(vec![vec![get()]; 7]);
    let history = record(
        address,
        &Workload {
            schema_version: 1,
            phases,
        },
    )
    .await
    .unwrap();
    server.await.unwrap();
    let saved = serde_json::to_vec(&history).unwrap();
    let restored = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        check(&restored, DEFAULT_BUDGET).unwrap().verdict,
        Verdict::Fail
    );
    assert_eq!(check(&restored, 0).unwrap().verdict, Verdict::Unknown);
}
