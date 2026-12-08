//! A controlled persistence experiment using the real service and WAL codec.
use std::path::Path;
#[cfg(not(feature = "simulation"))]
use std::{collections::BTreeMap, net::SocketAddr, time::Duration};

#[cfg(not(feature = "simulation"))]
use anyhow::Context;
use anyhow::{bail, Result};

#[cfg(not(feature = "simulation"))]
use crate::{
    history::{self, Action, History, Operation, Outcome, Verdict},
    network::{self, WireRequest, WireResponse},
    report::{self, Event, Report, Scenario},
    service::{self, NodeConfig, RunningNode},
    storage::{ModelDisk, Store},
    types::Node,
};

#[cfg(not(feature = "simulation"))]
async fn stop(nodes: &mut Vec<RunningNode>) -> Result<()> {
    let mut first_error = None;
    for node in nodes.drain(..) {
        if let Err(error) = node.shutdown().await {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(not(feature = "simulation"))]
async fn ready(nodes: &[RunningNode]) -> Result<usize> {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let states: Vec<_> = nodes
                .iter()
                .map(|node| node.raft.metrics().borrow().clone())
                .collect();
            if let Some(leader) = states[0].current_leader {
                if states.iter().all(|m| {
                    m.current_leader == Some(leader)
                        && m.last_applied.is_some()
                        && m.last_applied == states[0].last_applied
                }) {
                    return Ok((leader - 1) as usize);
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .context("cluster did not converge within the demo deadline")?
}

/// Runs a fixed sequence rather than claiming bitwise deterministic native
/// scheduling. The modeled disk makes the persistence boundary explicit.
#[cfg(not(feature = "simulation"))]
pub async fn scenario(early_ack: bool) -> Result<Scenario> {
    let disks: Vec<_> = (0..3).map(|_| ModelDisk::new()).collect();
    let mut nodes = Vec::new();
    let result = async {
        for (i, disk) in disks.iter().enumerate() {
            nodes.push(service::start_with_store(NodeConfig {
                id: i as u64 + 1, listen: "127.0.0.1:0".parse()?, peers: BTreeMap::new(),
                data_dir: Default::default(),
            }, Store::open_model(disk.clone())?).await?);
        }
        let addresses: Vec<SocketAddr> = nodes.iter().map(|node| node.addr).collect();
        let peers: BTreeMap<_, _> = addresses.iter().enumerate()
            .map(|(i, addr)| (i as u64 + 1, Node { addr: addr.to_string() })).collect();
        nodes[0].raft.initialize(peers.clone()).await?;
        let leader = ready(&nodes).await?;
        for disk in &disks { disk.set_early_ack(early_ack)?; }
        let outcome = match network::request(nodes[leader].addr, WireRequest::Put {
            key: "example".into(), value: "acknowledged".into(),
        }).await? {
            WireResponse::Value { value } => Outcome::PutResult { previous: value },
            _ => bail!("demo write did not receive a success acknowledgement"),
        };
        let history_put = Operation { id: 1, call: 0, completion: Some(1),
            action: Action::Put { key: "example".into(), value: "acknowledged".into() },
            outcome };
        stop(&mut nodes).await?;
        let pending: usize = disks.iter().map(|disk| disk.byte_counts()
            .map(|(volatile, durable)| volatile.saturating_sub(durable))).collect::<std::io::Result<Vec<_>>>()?.iter().sum();
        for disk in &disks { disk.crash()?; disk.set_early_ack(false)?; }
        for (i, disk) in disks.iter().enumerate() {
            nodes.push(service::start_with_store(NodeConfig {
                id: i as u64 + 1, listen: addresses[i], peers: peers.clone(),
                data_dir: Default::default(),
            }, Store::open_model(disk.clone())?).await?);
        }
        let leader = ready(&nodes).await?;
        let value = match network::request(nodes[leader].addr, WireRequest::Get { key: "example".into() }).await? {
            WireResponse::Value { value } => value,
            _ => bail!("demo recovery read unavailable"),
        };
        let history = History { schema_version: 2, operations: vec![history_put, Operation {
            id: 2, call: 2, completion: Some(3), action: Action::Get { key: "example".into() },
            outcome: Outcome::Ok { value: value.clone() },
        }] };
        let check = history::check(&history, history::DEFAULT_BUDGET).map_err(anyhow::Error::msg)?;
        let expected = if early_ack { Verdict::Fail } else { Verdict::Pass };
        if check.verdict != expected { bail!("demo did not exhibit the expected persistence behavior"); }
        Ok(Scenario {
            name: if early_ack { "Acknowledged before flush" } else { "Acknowledged after flush" }.into(),
            early_ack, history, check,
            events: vec![
                Event { step: 1, description: "Initialize three real Raft nodes with durable baseline membership.".into() },
                Event { step: 2, description: "Write example = acknowledged through the framed client protocol; receive success.".into() },
                Event { step: 3, description: format!("Stop the participants and discard {pending} unflushed WAL bytes across their modeled disks.") },
                Event { step: 4, description: "Reopen the same WAL format and restart all three nodes; wait for a leader and convergence.".into() },
                Event { step: 5, description: format!("A linearizable read returns {}.", if value.is_some() { "the acknowledged value" } else { "no value" }) },
            ],
        })
    }.await;
    let cleanup = stop(&mut nodes).await;
    match (result, cleanup) {
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(report), Ok(())) => Ok(report),
    }
}

#[cfg(not(feature = "simulation"))]
pub async fn run(output: &Path) -> Result<()> {
    if output.exists() {
        bail!("output directory already exists; choose a new path");
    }
    let faulty = scenario(true).await?;
    let correct = scenario(false).await?;
    let report = Report { schema_version: 1,
        model: "The model discards bytes that were not flushed. Both scenarios run the same service, Raft library, WAL serialization and recovery code. The early acknowledgement is an intentional adapter fault, not an OpenRaft defect. Scenario steps and verdicts are repeatable; native election timing is not a deterministic trace.".into(),
        scenarios: vec![faulty, correct] };
    std::fs::create_dir(output).context("create fresh report directory")?;
    report::write(output, &report)?;
    println!("Faulty adapter: violation detected. Correct adapter: history consistent. Open report.html in the output directory.");
    Ok(())
}

#[cfg(feature = "simulation")]
pub async fn run(_output: &Path) -> Result<()> {
    bail!("run the native demo without the simulation feature; use simulation tests for virtual networking")
}

#[cfg(all(test, not(feature = "simulation")))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn real_cluster_exposes_early_ack_and_preserves_correct_write() {
        assert_eq!(scenario(true).await.unwrap().check.verdict, Verdict::Fail);
        assert_eq!(scenario(false).await.unwrap().check.verdict, Verdict::Pass);
    }
}
