#![cfg(not(feature = "simulation"))]

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use quorumlens::network::{request, WireRequest, WireResponse};
use quorumlens::service::{start_node, NodeConfig, RunningNode};
use quorumlens::types::Node;

async fn wait_leader(nodes: &[RunningNode]) -> usize {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let states: Vec<_> = nodes
                .iter()
                .map(|n| n.raft.metrics().borrow().clone())
                .collect();
            if let Some(id) = states[0].current_leader {
                if states.iter().all(|m| {
                    m.current_leader == Some(id)
                        && m.last_applied.is_some()
                        && m.last_applied == states[0].last_applied
                }) {
                    return id as usize - 1;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("cluster must converge")
}

async fn shutdown(nodes: Vec<RunningNode>) {
    for node in nodes {
        node.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_nodes_restart_with_identity_and_recover_acknowledged_data() {
    let directory = tempfile::tempdir().unwrap();
    let reserved: Vec<_> = (0..3)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let addresses: Vec<SocketAddr> = reserved
        .iter()
        .map(|listener| listener.local_addr().unwrap())
        .collect();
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
    let configs: Vec<_> = addresses
        .iter()
        .enumerate()
        .map(|(i, address)| NodeConfig {
            id: i as u64 + 1,
            listen: *address,
            peers: peers.clone(),
            data_dir: directory.path().join(format!("n{}", i + 1)),
        })
        .collect();
    let mut nodes = Vec::new();
    for (listener, config) in reserved.into_iter().zip(&configs) {
        drop(listener);
        nodes.push(start_node(config.clone()).await.unwrap());
    }
    assert!(matches!(
        request(addresses[0], WireRequest::Init).await.unwrap(),
        WireResponse::Ok
    ));
    let leader = wait_leader(&nodes).await;
    assert!(matches!(
        request(
            addresses[leader],
            WireRequest::Put {
                key: "answer".into(),
                value: "42".into()
            }
        )
        .await
        .unwrap(),
        WireResponse::Value { value: None }
    ));
    assert!(
        matches!(request(addresses[leader], WireRequest::Put { key: "".into(), value: "bad".into() }).await.unwrap(), WireResponse::Error { code, .. } if code == "key_size")
    );
    wait_leader(&nodes).await;
    shutdown(nodes).await;

    let mut nodes = Vec::new();
    for config in &configs {
        nodes.push(start_node(config.clone()).await.unwrap());
    }
    let leader = wait_leader(&nodes).await;
    assert!(
        matches!(request(addresses[leader], WireRequest::Get { key: "answer".into() }).await.unwrap(), WireResponse::Value { value: Some(value) } if value == "42")
    );
    shutdown(nodes).await;

    let mut wrong_identity = configs[0].clone();
    wrong_identity.peers.get_mut(&2).unwrap().addr = "127.0.0.1:1".into();
    assert!(start_node(wrong_identity).await.is_err());
}

#[test]
fn membership_rejects_external_and_duplicate_endpoints() {
    let mut peers: BTreeMap<_, _> = (1..=3)
        .map(|id| {
            (
                id,
                Node {
                    addr: format!("127.0.0.1:{}", 7400 + id),
                },
            )
        })
        .collect();
    assert!(quorumlens::service::validate_members(&peers).is_ok());
    peers.get_mut(&2).unwrap().addr = "192.0.2.1:7402".into();
    assert!(quorumlens::service::validate_members(&peers).is_err());
    peers.get_mut(&2).unwrap().addr = peers[&1].addr.clone();
    assert!(quorumlens::service::validate_members(&peers).is_err());
}
