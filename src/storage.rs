use crate::block::Block;
use crate::state::State;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

const SNAPSHOT_VERSION: u32 = 2;

#[derive(Debug, Serialize, Deserialize)]
struct ChainSnapshot {
    version: u32,
    chain: Vec<Block>,
    state: State,
}

#[derive(Debug)]
pub enum StorageError {
    Io(std::io::Error),
    Serialization(serde_json::Error),
    InvalidSnapshot,
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "storage I/O error: {error}"),
            Self::Serialization(error) => {
                write!(f, "snapshot serialization error: {error}")
            }
            Self::InvalidSnapshot => {
                write!(f, "snapshot is invalid or inconsistent")
            }
        }
    }
}

impl std::error::Error for StorageError {}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error)
    }
}

pub fn save_chain(
    path: impl AsRef<Path>,
    chain: &[Block],
    state: &State,
) -> Result<(), StorageError> {
    let path = path.as_ref();

    if chain.is_empty() {
        return Err(StorageError::InvalidSnapshot);
    }

    let replayed_state =
        State::replay(chain).map_err(|_| StorageError::InvalidSnapshot)?;

    if &replayed_state != state {
        return Err(StorageError::InvalidSnapshot);
    }

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let temporary_path = path.with_extension("json.tmp");
    let file = File::create(&temporary_path)?;
    let mut writer = BufWriter::new(file);

    let snapshot = ChainSnapshot {
        version: SNAPSHOT_VERSION,
        chain: chain.to_vec(),
        state: state.clone(),
    };

    serde_json::to_writer_pretty(&mut writer, &snapshot)?;
    writer.flush()?;
    writer.get_ref().sync_all()?;
    drop(writer);

    fs::rename(temporary_path, path)?;

    Ok(())
}

pub fn load_chain(
    path: impl AsRef<Path>,
) -> Result<(Vec<Block>, State), StorageError> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let snapshot: ChainSnapshot = serde_json::from_reader(reader)?;

    if snapshot.version != SNAPSHOT_VERSION || snapshot.chain.is_empty() {
        return Err(StorageError::InvalidSnapshot);
    }

    for (index, block) in snapshot.chain.iter().enumerate() {
        if block.index != index as u64 || !block.is_valid() {
            return Err(StorageError::InvalidSnapshot);
        }

        if index == 0 {
            if block.previous_hash != "GENESIS"
                || !block.transactions.is_empty()
            {
                return Err(StorageError::InvalidSnapshot);
            }
        } else {
            let previous = &snapshot.chain[index - 1];

            if block.index != previous.index.saturating_add(1)
                || block.previous_hash != previous.hash
                || block.timestamp < previous.timestamp
                || !block.allocations.is_empty()
            {
                return Err(StorageError::InvalidSnapshot);
            }
        }
    }

    let replayed_state =
        State::replay(&snapshot.chain).map_err(|_| StorageError::InvalidSnapshot)?;

    if replayed_state != snapshot.state {
        return Err(StorageError::InvalidSnapshot);
    }

    Ok((snapshot.chain, replayed_state))
}

#[cfg(test)]
mod tests {
    use super::{load_chain, save_chain, StorageError};
    use crate::blockchain::Blockchain;
    use std::collections::BTreeMap;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_path(label: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        std::env::temp_dir().join(format!(
            "apraxus-{label}-{}-{unique}.json",
            std::process::id()
        ))
    }

    #[test]
    fn valid_snapshot_round_trip_preserves_chain_and_state() {
        let path = temporary_path("snapshot-round-trip");
        let mut allocations = BTreeMap::new();
        allocations.insert("alice".to_string(), 1_000);

        let chain = Blockchain::with_allocations(allocations).unwrap();
        assert!(chain.save(&path).is_ok());

        let loaded = Blockchain::load(&path).unwrap();
        assert!(loaded.is_valid());
        assert_eq!(loaded.chain.len(), 1);
        assert_eq!(loaded.balance_of("alice"), 1_000);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn malformed_snapshot_is_rejected() {
        let path = temporary_path("snapshot-malformed");
        fs::write(&path, "{not valid json").unwrap();

        assert!(matches!(
            load_chain(&path),
            Err(StorageError::Serialization(_))
        ));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn empty_chain_snapshot_is_rejected() {
        let path = temporary_path("snapshot-empty-chain");
        let mut allocations = BTreeMap::new();
        allocations.insert("alice".to_string(), 1_000);
        let chain = Blockchain::with_allocations(allocations).unwrap();
        assert!(chain.save(&path).is_ok());

        let contents = fs::read_to_string(&path).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&contents).unwrap();
        value["chain"] = serde_json::json!([]);
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();

        assert!(matches!(
            load_chain(&path),
            Err(StorageError::InvalidSnapshot)
        ));

        let _ = fs::remove_file(path);
    }
}
