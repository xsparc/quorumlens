//! Bounded, versioned, one-request-per-connection protocol for trusted local peers.
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use openraft::error::{InstallSnapshotError, RPCError, RaftError, RemoteError, Unreachable};
use openraft::network::RPCOption;
use openraft::raft::{
    AppendEntriesRequest, AppendEntriesResponse, InstallSnapshotRequest, InstallSnapshotResponse,
    VoteRequest, VoteResponse,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::types::{Node, NodeId, TypeConfig};

#[cfg(not(feature = "simulation"))]
pub use tokio::net::{TcpListener, TcpStream};
#[cfg(feature = "simulation")]
pub use turmoil::net::{TcpListener, TcpStream};

pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "op",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum WireRequest {
    Init,
    Put { key: String, value: String },
    Get { key: String },
    Status,
    Append(Box<AppendEntriesRequest<TypeConfig>>),
    Vote(VoteRequest<NodeId>),
    Snapshot(Box<InstallSnapshotRequest<TypeConfig>>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum WireResponse {
    Ok,
    Value {
        value: Option<String>,
    },
    Status {
        id: NodeId,
        leader: Option<NodeId>,
        term: u64,
        last_applied: Option<u64>,
        state: String,
    },
    Error {
        code: String,
        leader: Option<NodeId>,
    },
    Append(Result<AppendEntriesResponse<NodeId>, RaftError<NodeId>>),
    Vote(Result<VoteResponse<NodeId>, RaftError<NodeId>>),
    Snapshot(Result<InstallSnapshotResponse<NodeId>, RaftError<NodeId, InstallSnapshotError>>),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub version: u8,
    pub target: Option<NodeId>,
    pub request: WireRequest,
}

pub fn validate_address(address: SocketAddr) -> io::Result<()> {
    #[cfg(not(feature = "simulation"))]
    if !address.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "loopback_required",
        ));
    }
    if address.port() == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "port_required"));
    }
    Ok(())
}

pub async fn read_frame<T: DeserializeOwned, R: AsyncRead + Unpin>(
    reader: &mut R,
) -> io::Result<T> {
    let size = reader.read_u32().await? as usize;
    if size == 0 || size > MAX_FRAME_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame_size"));
    }
    let mut data = vec![0; size];
    reader.read_exact(&mut data).await?;
    serde_json::from_slice(&data)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid_json"))
}

pub async fn write_frame<T: Serialize, W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &T,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid_json"))?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame_size"));
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}

pub async fn request(address: SocketAddr, request: WireRequest) -> io::Result<WireResponse> {
    request_target(address, None, request, REQUEST_TIMEOUT).await
}

async fn request_target(
    address: SocketAddr,
    target: Option<NodeId>,
    request: WireRequest,
    timeout: Duration,
) -> io::Result<WireResponse> {
    validate_address(address)?;
    tokio::time::timeout(timeout, async {
        let mut socket = TcpStream::connect(address).await?;
        write_frame(
            &mut socket,
            &Envelope {
                version: 1,
                target,
                request,
            },
        )
        .await?;
        read_frame(&mut socket).await
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "request_timeout"))?
}

#[derive(Clone, Debug, Default)]
pub struct Network;

pub struct Connection {
    target: NodeId,
    node: Node,
}

impl openraft::RaftNetworkFactory<TypeConfig> for Network {
    type Network = Connection;
    async fn new_client(&mut self, target: NodeId, node: &Node) -> Connection {
        Connection {
            target,
            node: node.clone(),
        }
    }
}

impl Connection {
    async fn send(&self, request: WireRequest, option: RPCOption) -> io::Result<WireResponse> {
        let address = self
            .node
            .addr
            .parse()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "peer_address"))?;
        request_target(address, Some(self.target), request, option.soft_ttl()).await
    }

    fn network_error<E>(&self, error: io::Error) -> RPCError<NodeId, Node, E>
    where
        E: std::error::Error,
    {
        // Unreachable asks OpenRaft to apply its bounded reconnect backoff.
        RPCError::Unreachable(Unreachable::new(&error))
    }
}

impl openraft::RaftNetwork<TypeConfig> for Connection {
    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<TypeConfig>,
        option: RPCOption,
    ) -> Result<AppendEntriesResponse<NodeId>, RPCError<NodeId, Node, RaftError<NodeId>>> {
        match self
            .send(WireRequest::Append(Box::new(rpc)), option)
            .await
            .map_err(|e| self.network_error(e))?
        {
            WireResponse::Append(result) => result.map_err(|e| {
                RPCError::RemoteError(RemoteError::new_with_node(
                    self.target,
                    self.node.clone(),
                    e,
                ))
            }),
            _ => {
                Err(self.network_error(io::Error::new(io::ErrorKind::InvalidData, "response_type")))
            }
        }
    }

    async fn vote(
        &mut self,
        rpc: VoteRequest<NodeId>,
        option: RPCOption,
    ) -> Result<VoteResponse<NodeId>, RPCError<NodeId, Node, RaftError<NodeId>>> {
        match self
            .send(WireRequest::Vote(rpc), option)
            .await
            .map_err(|e| self.network_error(e))?
        {
            WireResponse::Vote(result) => result.map_err(|e| {
                RPCError::RemoteError(RemoteError::new_with_node(
                    self.target,
                    self.node.clone(),
                    e,
                ))
            }),
            _ => {
                Err(self.network_error(io::Error::new(io::ErrorKind::InvalidData, "response_type")))
            }
        }
    }

    async fn install_snapshot(
        &mut self,
        rpc: InstallSnapshotRequest<TypeConfig>,
        option: RPCOption,
    ) -> Result<
        InstallSnapshotResponse<NodeId>,
        RPCError<NodeId, Node, RaftError<NodeId, InstallSnapshotError>>,
    > {
        match self
            .send(WireRequest::Snapshot(Box::new(rpc)), option)
            .await
            .map_err(|e| self.network_error(e))?
        {
            WireResponse::Snapshot(result) => result.map_err(|e| {
                RPCError::RemoteError(RemoteError::new_with_node(
                    self.target,
                    self.node.clone(),
                    e,
                ))
            }),
            _ => {
                Err(self.network_error(io::Error::new(io::ErrorKind::InvalidData, "response_type")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_oversized_frame_before_allocation() {
        let mut bytes = ((MAX_FRAME_BYTES + 1) as u32)
            .to_be_bytes()
            .as_slice()
            .to_vec();
        assert_eq!(
            read_frame::<Envelope, _>(&mut bytes.as_slice())
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        bytes.clear();
    }

    #[tokio::test]
    async fn rejects_truncated_and_unknown_fields() {
        let bytes = [0, 0, 0, 5, b'{'];
        assert!(read_frame::<Envelope, _>(&mut bytes.as_slice())
            .await
            .is_err());
        assert!(serde_json::from_str::<Envelope>(
            r#"{"version":1,"target":null,"request":{"op":"status"},"extra":1}"#
        )
        .is_err());
    }
}
