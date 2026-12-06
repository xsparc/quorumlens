//! A fixed-membership local service around OpenRaft and the durable store.
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Context};
use openraft::{Config, EntryPayload, SnapshotPolicy};
use tokio::sync::{Mutex, Semaphore};
use tokio::task::{JoinHandle, JoinSet};

use crate::network::{
    self, Envelope, Network, TcpListener, WireRequest, WireResponse, REQUEST_TIMEOUT,
};
use crate::storage::Store;
use crate::types::{validate_key, validate_request, Node, NodeId, Raft, Request};

#[derive(Clone, Debug)]
pub struct NodeConfig {
    pub id: NodeId,
    pub listen: SocketAddr,
    pub peers: BTreeMap<NodeId, Node>,
    pub data_dir: PathBuf,
}

pub struct RunningNode {
    pub raft: Raft,
    pub store: Store,
    pub addr: SocketAddr,
    server: JoinHandle<io::Result<()>>,
}

impl RunningNode {
    pub async fn shutdown(self) -> anyhow::Result<()> {
        self.server.abort();
        let _ = self.server.await;
        self.raft
            .shutdown()
            .await
            .map_err(|_| anyhow::anyhow!("raft_shutdown"))
    }
}

pub fn validate_members(peers: &BTreeMap<NodeId, Node>) -> anyhow::Result<()> {
    if peers.keys().copied().collect::<Vec<_>>() != [1, 2, 3] {
        bail!("three_fixed_members_required");
    }
    let mut addresses = BTreeSet::new();
    for node in peers.values() {
        let address: SocketAddr = node.addr.parse().context("peer_address")?;
        network::validate_address(address)?;
        if !addresses.insert(address) {
            bail!("duplicate_peer_address");
        }
    }
    Ok(())
}

pub async fn start_node(config: NodeConfig) -> anyhow::Result<RunningNode> {
    validate_members(&config.peers)?;
    if config.peers.get(&config.id).map(|n| &n.addr) != Some(&config.listen.to_string()) {
        bail!("listen_peer_mismatch");
    }
    let store = Store::open(&config.data_dir).context("store_open")?;
    bind_identity(&config)?;
    start_with_store(config, store).await
}

fn bind_identity(config: &NodeConfig) -> anyhow::Result<()> {
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    let path = config.data_dir.join("node.json");
    let expected = serde_json::to_vec(&(config.id, &config.peers))?;
    match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => {
            file.write_all(&expected)?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(&path)?.file_type().is_symlink()
                || fs::metadata(&path)?.len() > 4096
            {
                bail!("invalid_node_identity");
            }
            if fs::read(&path)? != expected {
                bail!("node_identity_mismatch");
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Start a node with an explicitly supplied store. Empty peers and ephemeral
/// ports support in-process tests; the CLI uses the stricter `start_node` entry.
pub async fn start_with_store(config: NodeConfig, store: Store) -> anyhow::Result<RunningNode> {
    if !(1..=3).contains(&config.id) {
        bail!("node_id");
    }
    #[cfg(not(feature = "simulation"))]
    if !config.listen.ip().is_loopback() {
        bail!("loopback_required");
    }
    if !config.peers.is_empty() {
        validate_members(&config.peers)?;
    }
    #[cfg(not(feature = "simulation"))]
    let bind_addr = config.listen;
    #[cfg(feature = "simulation")]
    let bind_addr = SocketAddr::from(([0, 0, 0, 0], config.listen.port()));
    let listener = TcpListener::bind(bind_addr)
        .await
        .context("listener_bind")?;
    #[cfg(not(feature = "simulation"))]
    let addr = listener.local_addr()?;
    #[cfg(feature = "simulation")]
    let addr = config.listen;
    let raft_config = Config {
        cluster_name: "quorumlens".into(),
        heartbeat_interval: 100,
        election_timeout_min: 500,
        election_timeout_max: 900,
        max_payload_entries: 8,
        snapshot_policy: SnapshotPolicy::Never,
        replication_lag_threshold: 100_001,
        snapshot_max_chunk_size: 16 * 1024,
        ..Config::default()
    }
    .validate()?;
    let raft = Raft::new(
        config.id,
        Arc::new(raft_config),
        Network,
        store.clone(),
        store.clone(),
    )
    .await?;
    let state = Arc::new(Service {
        id: config.id,
        raft: raft.clone(),
        store: store.clone(),
        peers: config.peers,
        admission: Mutex::new(()),
    });
    let server = tokio::spawn(serve(listener, state));
    Ok(RunningNode {
        raft,
        store,
        addr,
        server,
    })
}

struct Service {
    id: NodeId,
    raft: Raft,
    store: Store,
    peers: BTreeMap<NodeId, Node>,
    admission: Mutex<()>,
}

async fn serve(listener: TcpListener, state: Arc<Service>) -> io::Result<()> {
    let limit = Arc::new(Semaphore::new(64));
    let mut requests = JoinSet::new();
    loop {
        tokio::select! {
            result = listener.accept(), if requests.len() < 64 => {
                let (mut socket, _) = result?;
                let Ok(permit) = limit.clone().try_acquire_owned() else { continue; };
                let state = state.clone();
                requests.spawn(async move {
                    let _permit = permit;
                    let _ = tokio::time::timeout(REQUEST_TIMEOUT, async {
                        let envelope: Envelope = network::read_frame(&mut socket).await?;
                        let response = if envelope.version != 1 || envelope.target.is_some_and(|id| id != state.id) {
                            state.error("protocol_identity")
                        } else { state.handle(envelope.request).await };
                        network::write_frame(&mut socket, &response).await
                    }).await;
                });
            }
            _ = requests.join_next(), if !requests.is_empty() => {}
        }
    }
}

impl Service {
    fn error(&self, code: &str) -> WireResponse {
        WireResponse::Error {
            code: code.into(),
            leader: self.raft.metrics().borrow().current_leader,
        }
    }

    async fn handle(&self, request: WireRequest) -> WireResponse {
        match request {
            WireRequest::Status => {
                let metrics = self.raft.metrics().borrow().clone();
                WireResponse::Status {
                    id: self.id,
                    leader: metrics.current_leader,
                    term: metrics.current_term,
                    last_applied: metrics.last_applied.map(|id| id.index),
                    state: format!("{:?}", metrics.state),
                }
            }
            WireRequest::Init => {
                if validate_members(&self.peers).is_err() {
                    return self.error("members_unconfigured");
                }
                match self.raft.initialize(self.peers.clone()).await {
                    Ok(()) => WireResponse::Ok,
                    Err(_) => self.error("initialize_failed"),
                }
            }
            WireRequest::Put { key, value } => {
                let request = Request { key, value };
                if let Err(code) = validate_request(&request) {
                    return self.error(code);
                }
                let _guard = self.admission.lock().await;
                if self
                    .store
                    .can_accept_put(&request.key, &request.value)
                    .is_err()
                {
                    return self.error("storage_capacity");
                }
                match self.raft.client_write(request).await {
                    Ok(response) => WireResponse::Value {
                        value: response.data.value,
                    },
                    Err(_) => self.error("write_unknown"),
                }
            }
            WireRequest::Get { key } => {
                if let Err(code) = validate_key(&key) {
                    return self.error(code);
                }
                if self.raft.ensure_linearizable().await.is_err() {
                    return self.error("read_unavailable");
                }
                match self.store.get(&key) {
                    Ok(value) => WireResponse::Value { value },
                    Err(_) => self.error("storage_unavailable"),
                }
            }
            WireRequest::Append(rpc) => {
                if rpc.entries.iter().any(|entry| match &entry.payload {
                    EntryPayload::Normal(request) => validate_request(request).is_err(),
                    EntryPayload::Membership(members) => {
                        let nodes: BTreeMap<NodeId, Node> = members
                            .nodes()
                            .map(|(id, node)| (*id, node.clone()))
                            .collect();
                        validate_members(&nodes).is_err()
                            || members.get_joint_config() != &vec![BTreeSet::from([1, 2, 3])]
                            || (!self.peers.is_empty() && nodes != self.peers)
                    }
                    EntryPayload::Blank => false,
                }) {
                    return self.error("invalid_entries");
                }
                WireResponse::Append(self.raft.append_entries(*rpc).await)
            }
            WireRequest::Vote(rpc) => WireResponse::Vote(self.raft.vote(rpc).await),
            WireRequest::Snapshot(_) => self.error("snapshots_disabled"),
        }
    }
}
