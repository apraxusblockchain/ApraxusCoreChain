use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

pub const DEFAULT_MAX_PEERS: usize = 32;
pub const MAX_ALLOWED_PEERS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeConfig {
    pub chain_id: String,
    pub node_id: String,
    pub listen_addr: SocketAddr,
    pub max_peers: usize,
    pub seed_peers: Vec<SocketAddr>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NodeConfigError {
    EmptyChainId,
    EmptyNodeId,
    InvalidPeerLimit,
    DuplicateSeedPeer,
    SelfAsSeedPeer,
}

impl NodeConfig {
    pub fn validate(&self) -> Result<(), NodeConfigError> {
        if self.chain_id.trim().is_empty() {
            return Err(NodeConfigError::EmptyChainId);
        }

        if self.node_id.trim().is_empty() {
            return Err(NodeConfigError::EmptyNodeId);
        }

        if self.max_peers == 0 || self.max_peers > MAX_ALLOWED_PEERS {
            return Err(NodeConfigError::InvalidPeerLimit);
        }

        let mut unique_peers = std::collections::HashSet::new();

        for peer in &self.seed_peers {
            if *peer == self.listen_addr {
                return Err(NodeConfigError::SelfAsSeedPeer);
            }

            if !unique_peers.insert(peer) {
                return Err(NodeConfigError::DuplicateSeedPeer);
            }
        }

        Ok(())
    }

    pub fn local_development() -> Self {
        let listen_addr = std::env::var("APRAXUS_LISTEN_ADDR")
            .unwrap_or_else(|_| "127.0.0.1:30303".to_string())
            .parse()
            .expect("APRAXUS_LISTEN_ADDR must be a valid socket address");

        Self {
            chain_id: std::env::var("APRAXUS_CHAIN_ID")
                .unwrap_or_else(|_| "apraxus-local-v1".to_string()),
            node_id: std::env::var("APRAXUS_NODE_ID")
                .unwrap_or_else(|_| "apraxus-node-local".to_string()),
            listen_addr,
            max_peers: DEFAULT_MAX_PEERS,
            seed_peers: std::env::var("APRAXUS_SEED_PEERS")
                .unwrap_or_default()
                .split(',')
                .filter_map(|peer| {
                    let peer = peer.trim();
                    if peer.is_empty() {
                        None
                    } else {
                        peer.parse().ok()
                    }
                })
                .collect(),
        }
    }
}
