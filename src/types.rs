use serde::{Deserialize, Serialize};
use std::io::Cursor;

pub type NodeId = u64;
pub type Node = openraft::BasicNode;

/// The only application mutation supported by the first release.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Response {
    pub value: Option<String>,
}

#[cfg(not(feature = "simulation"))]
type Runtime = openraft::TokioRuntime;
#[cfg(feature = "simulation")]
type Runtime = crate::runtime::SeededRuntime;

openraft::declare_raft_types!(
    pub TypeConfig:
        D = Request,
        R = Response,
        NodeId = NodeId,
        Node = Node,
        AsyncRuntime = Runtime,
);

pub type Entry = openraft::Entry<TypeConfig>;
pub type Raft = openraft::Raft<TypeConfig>;
pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_VALUE_BYTES: usize = 4096;

pub fn validate_key(key: &str) -> Result<(), &'static str> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        Err("key_size")
    } else {
        Ok(())
    }
}

pub fn validate_request(request: &Request) -> Result<(), &'static str> {
    validate_key(&request.key)?;
    if request.value.len() > MAX_VALUE_BYTES {
        Err("value_size")
    } else {
        Ok(())
    }
}
