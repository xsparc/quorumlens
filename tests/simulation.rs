#![cfg(feature = "simulation")]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use quorumlens::network::{request, WireRequest, WireResponse};
use quorumlens::service::{start_with_store, NodeConfig};
use quorumlens::storage::{ModelDisk, Store};
use quorumlens::types::Node;

async fn leader(addresses: &[SocketAddr], excluded: Option<u64>) -> anyhow::Result<u64> {
    for _ in 0..150 {
        let mut seen = BTreeMap::<u64, usize>::new();
        for address in addresses {
            if let Ok(WireResponse::Status {
                leader: Some(id), ..
            }) = request(*address, WireRequest::Status).await
            {
                if Some(id) != excluded {
                    *seen.entry(id).or_default() += 1;
                }
            }
        }
        if let Some((id, _)) = seen.into_iter().find(|(_, count)| *count >= 2) {
            return Ok(id);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("leader_timeout")
}

fn run(seed: u64) -> Vec<String> {
    let addresses: Vec<SocketAddr> = (1..=3)
        .map(|id| format!("10.0.0.{id}:7400").parse().unwrap())
        .collect();
    let peers: BTreeMap<_, _> = addresses
        .iter()
        .enumerate()
        .map(|(i, addr)| {
            (
                i as u64 + 1,
                Node {
                    addr: addr.to_string(),
                },
            )
        })
        .collect();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut builder = turmoil::Builder::new();
    builder
        .rng_seed(seed)
        .min_message_latency(Duration::from_millis(1))
        .max_message_latency(Duration::from_millis(3))
        .simulation_duration(Duration::from_secs(30));
    let mut simulation = builder.build();
    for (index, address) in addresses.iter().enumerate() {
        let id = index as u64 + 1;
        let config = NodeConfig {
            id,
            listen: *address,
            peers: peers.clone(),
            data_dir: Default::default(),
        };
        let disk = ModelDisk::new();
        simulation.host(address.ip(), move || {
            let config = config.clone();
            let disk = disk.clone();
            async move {
                quorumlens::runtime::seeded(seed ^ id, async move {
                    let _node = start_with_store(config, Store::open_model(disk)?).await?;
                    std::future::pending::<()>().await;
                    Ok(())
                })
                .await
            }
        });
    }
    let output = trace.clone();
    simulation.client("client", async move {
        // The controlled client waits for listeners without treating wall time as evidence.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(matches!(request(addresses[0], WireRequest::Init).await?, WireResponse::Ok));
        let first = leader(&addresses, None).await?;
        let old = addresses[first as usize - 1];
        output.lock().unwrap().push(format!("leader:{first}"));
        assert!(matches!(request(old, WireRequest::Put { key: "key".into(), value: "before".into() }).await?, WireResponse::Value { .. }));
        for address in &addresses { if *address != old { turmoil::partition(old.ip(), address.ip()); } }
        let second = leader(&addresses, Some(first)).await?;
        output.lock().unwrap().push(format!("leader:{second}"));
        let new = addresses[second as usize - 1];
        assert!(matches!(request(new, WireRequest::Put { key: "key".into(), value: "after".into() }).await?, WireResponse::Value { .. }));
        assert!(matches!(request(old, WireRequest::Get { key: "key".into() }).await?, WireResponse::Error { .. }));
        let current = leader(&addresses, Some(first)).await?;
        let read = request(addresses[current as usize - 1], WireRequest::Get { key: "key".into() }).await?;
        assert!(matches!(read, WireResponse::Value { value: Some(ref value) } if value == "after"), "unexpected read: {read:?}");
        output.lock().unwrap().push("majority:after;minority:unavailable".into());
        for address in &addresses { if *address != old { turmoil::repair(old.ip(), address.ip()); } }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let final_leader = leader(&addresses, None).await?;
        assert!(matches!(request(addresses[final_leader as usize - 1], WireRequest::Get { key: "key".into() }).await?, WireResponse::Value { value: Some(value) } if value == "after"));
        output.lock().unwrap().push("healed:after".into());
        Ok(())
    });
    simulation.run().unwrap();
    Arc::try_unwrap(trace).unwrap().into_inner().unwrap()
}

#[test]
fn same_seed_repeats_partition_failover_outcomes() {
    let first = run(42);
    assert_eq!(first, run(42));
    assert_eq!(first.len(), 4);
}
