use crate::block::Block;
use crate::transaction::Transaction;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_BLOCK_BATCH: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeStatus {
    pub protocol_version: u32,
    pub chain_id: String,
    pub latest_block: u64,
    pub latest_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum NetworkMessage {
    Status(NodeStatus),
    NewTransaction(Transaction),
    NewBlock(Block),
    GetBlocks { start_height: u64, limit: u32 },
    Blocks { blocks: Vec<Block> },
    Ping { nonce: u64 },
    Pong { nonce: u64 },
}

impl NetworkMessage {
    pub fn validate(&self) -> bool {
        match self {
            Self::Status(status) => {
                status.protocol_version == PROTOCOL_VERSION
                    && !status.chain_id.trim().is_empty()
                    && !status.latest_hash.trim().is_empty()
            }
            Self::NewTransaction(tx) => tx.is_valid(),
            Self::NewBlock(block) => block.is_valid(),
            Self::GetBlocks { limit, .. } => *limit > 0 && (*limit as usize) <= MAX_BLOCK_BATCH,
            Self::Blocks { blocks } => blocks.len() <= MAX_BLOCK_BATCH,
            Self::Ping { .. } | Self::Pong { .. } => true,
        }
    }
}

pub fn status_for_chain(chain_id: &str, chain: &[Block]) -> io::Result<NodeStatus> {
    let latest = chain
        .last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Blockchain is empty"))?;

    Ok(NodeStatus {
        protocol_version: PROTOCOL_VERSION,
        chain_id: chain_id.to_string(),
        latest_block: latest.index,
        latest_hash: latest.hash.clone(),
    })
}

pub fn blocks_for_request(
    chain: &[Block],
    start_height: u64,
    limit: u32,
) -> io::Result<NetworkMessage> {
    if limit == 0 || limit as usize > MAX_BLOCK_BATCH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid block batch limit",
        ));
    }

    let start = usize::try_from(start_height)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Block height is too large"))?;

    if start >= chain.len() {
        return Ok(NetworkMessage::Blocks { blocks: Vec::new() });
    }

    let end = start.saturating_add(limit as usize).min(chain.len());
    Ok(NetworkMessage::Blocks {
        blocks: chain[start..end].to_vec(),
    })
}

pub const MAX_MESSAGE_SIZE: usize = 2 * 1024 * 1024;

pub fn write_message<W: Write>(writer: &mut W, message: &NetworkMessage) -> io::Result<()> {
    if !message.validate() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid network message",
        ));
    }

    let payload =
        serde_json::to_vec(message).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    if payload.is_empty() || payload.len() > MAX_MESSAGE_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Network message size exceeds limit",
        ));
    }

    let length =
        u32::try_from(payload.len()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    writer.write_all(&length.to_be_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()
}

pub fn read_message<R: Read>(reader: &mut R) -> io::Result<NetworkMessage> {
    let mut header = [0_u8; 4];
    reader.read_exact(&mut header)?;

    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > MAX_MESSAGE_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid network message size",
        ));
    }

    let mut payload = vec![0_u8; length];
    reader.read_exact(&mut payload)?;

    let message: NetworkMessage = serde_json::from_slice(&payload)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    if !message.validate() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid network message",
        ));
    }

    Ok(message)
}

pub const PEER_IO_TIMEOUT: Duration = Duration::from_secs(10);

pub fn exchange_with_peer(
    address: SocketAddr,
    message: &NetworkMessage,
) -> io::Result<NetworkMessage> {
    let mut stream = TcpStream::connect_timeout(&address, PEER_IO_TIMEOUT)?;

    stream.set_read_timeout(Some(PEER_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(PEER_IO_TIMEOUT))?;

    write_message(&mut stream, message)?;
    read_message(&mut stream)
}

pub fn fetch_blocks(address: SocketAddr, start_height: u64, limit: u32) -> io::Result<Vec<Block>> {
    match exchange_with_peer(
        address,
        &NetworkMessage::GetBlocks {
            start_height,
            limit,
        },
    )? {
        NetworkMessage::Blocks { blocks } => Ok(blocks),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Peer returned an unexpected response to GetBlocks",
        )),
    }
}

pub fn bind_listener(address: SocketAddr) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub fn configure_peer_stream(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(PEER_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(PEER_IO_TIMEOUT))?;
    Ok(())
}

pub fn handle_peer_connection(
    mut stream: TcpStream,
    local_status: &NodeStatus,
    chain: &[Block],
) -> io::Result<()> {
    configure_peer_stream(&stream)?;

    let request = read_message(&mut stream)?;

    let response = match request {
        NetworkMessage::Ping { nonce } => NetworkMessage::Pong { nonce },
        NetworkMessage::Status(_) => NetworkMessage::Status(local_status.clone()),
        NetworkMessage::GetBlocks {
            start_height,
            limit,
        } => blocks_for_request(chain, start_height, limit)?,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Message type is not handled by this peer endpoint",
            ));
        }
    };

    write_message(&mut stream, &response)
}

pub fn serve_one_connection(
    listener: &TcpListener,
    local_status: &NodeStatus,
    chain: &[Block],
) -> io::Result<()> {
    match listener.accept() {
        Ok((stream, _peer_address)) => handle_peer_connection(stream, local_status, chain),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn serve_forever(
    listener: TcpListener,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    max_peers: usize,
    chain_id: String,
    chain: std::sync::Arc<std::sync::RwLock<crate::blockchain::Blockchain>>,
) -> io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    if max_peers == 0 || max_peers > crate::node_config::MAX_ALLOWED_PEERS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid peer connection limit",
        ));
    }

    let active_peers = std::sync::Arc::new(AtomicUsize::new(0));

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer_address)) => {
                let reserved =
                    active_peers.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |active| {
                        (active < max_peers).then_some(active + 1)
                    });

                if reserved.is_err() {
                    drop(stream);
                    continue;
                }

                let peers = std::sync::Arc::clone(&active_peers);
                let peer_chain = std::sync::Arc::clone(&chain);
                let peer_chain_id = chain_id.clone();

                std::thread::spawn(move || {
                    let result = (|| -> io::Result<()> {
                        configure_peer_stream(&stream)?;
                        let mut stream = stream;
                        let request = read_message(&mut stream)?;

                        let guard = peer_chain
                            .read()
                            .map_err(|_| io::Error::other("Blockchain read lock is poisoned"))?;
                        let status = status_for_chain(&peer_chain_id, &guard.chain)?;

                        let response = match request {
                            NetworkMessage::Ping { nonce } => NetworkMessage::Pong { nonce },
                            NetworkMessage::Status(_) => NetworkMessage::Status(status),
                            NetworkMessage::GetBlocks {
                                start_height,
                                limit,
                            } => blocks_for_request(&guard.chain, start_height, limit)?,
                            _ => {
                                return Err(io::Error::new(
                                    io::ErrorKind::Unsupported,
                                    "Message type is not handled by this peer endpoint",
                                ));
                            }
                        };

                        write_message(&mut stream, &response)
                    })();

                    if let Err(error) = result {
                        eprintln!("Peer connection ended: {error}");
                    }
                    peers.fetch_sub(1, Ordering::AcqRel);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn status_reports_actual_chain_tip() {
        let block = Block::new(0, Default::default(), Vec::new(), "GENESIS".into());
        let status = status_for_chain("apraxus-test", &[block.clone()]).unwrap();

        assert_eq!(status.chain_id, "apraxus-test");
        assert_eq!(status.latest_block, 0);
        assert_eq!(status.latest_hash, block.hash);
    }

    #[test]
    fn status_rejects_empty_chain() {
        assert!(status_for_chain("apraxus-test", &[]).is_err());
    }

    #[test]
    fn block_batches_respect_requested_limit() {
        let genesis = Block::new(0, Default::default(), Vec::new(), "GENESIS".into());
        let second = Block::new(1, Default::default(), Vec::new(), genesis.hash.clone());
        let chain = vec![genesis, second];

        let response = blocks_for_request(&chain, 1, 1).unwrap();
        match response {
            NetworkMessage::Blocks { blocks } => {
                assert_eq!(blocks.len(), 1);
                assert_eq!(blocks[0].index, 1);
            }
            _ => panic!("Expected block batch"),
        }
    }

    #[test]
    fn block_batch_rejects_invalid_limits() {
        assert!(blocks_for_request(&[], 0, 0).is_err());
        assert!(blocks_for_request(&[], 0, (MAX_BLOCK_BATCH + 1) as u32).is_err());
    }

    #[test]
    fn framed_messages_round_trip() {
        let message = NetworkMessage::Ping { nonce: 42 };
        let mut buffer = Vec::new();

        write_message(&mut buffer, &message).unwrap();
        let decoded = read_message(&mut Cursor::new(buffer)).unwrap();

        match decoded {
            NetworkMessage::Ping { nonce } => assert_eq!(nonce, 42),
            _ => panic!("Unexpected message"),
        }
    }

    #[test]
    fn malformed_frame_length_is_rejected() {
        let mut input = Cursor::new(0_u32.to_be_bytes().to_vec());
        assert!(read_message(&mut input).is_err());
    }
}
