use crate::transaction::Transaction;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub index: u64,
    pub timestamp: u64,
    pub allocations: BTreeMap<String, u128>,
    pub transactions: Vec<Transaction>,
    pub previous_hash: String,
    pub hash: String,
}

impl Block {
    pub fn new(
        index: u64,
        allocations: BTreeMap<String, u128>,
        transactions: Vec<Transaction>,
        previous_hash: String,
    ) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("System clock is before UNIX epoch")
            .as_secs();

        let mut block = Self {
            index,
            timestamp,
            allocations,
            transactions,
            previous_hash,
            hash: String::new(),
        };

        block.hash = block.calculate_hash();
        block
    }

    pub fn calculate_hash(&self) -> String {
        let mut hasher = Sha256::new();

        hasher.update(b"APRAXUS_CORE_BLOCK_V2");
        hasher.update(self.index.to_be_bytes());
        hasher.update(self.timestamp.to_be_bytes());

        hasher.update((self.previous_hash.len() as u64).to_be_bytes());
        hasher.update(self.previous_hash.as_bytes());

        hasher.update((self.allocations.len() as u64).to_be_bytes());
        for (address, amount) in &self.allocations {
            hasher.update((address.len() as u64).to_be_bytes());
            hasher.update(address.as_bytes());
            hasher.update(amount.to_be_bytes());
        }

        hasher.update((self.transactions.len() as u64).to_be_bytes());

        for tx in &self.transactions {
            hasher.update((tx.sender.len() as u64).to_be_bytes());
            hasher.update(tx.sender.as_bytes());

            hasher.update((tx.recipient.len() as u64).to_be_bytes());
            hasher.update(tx.recipient.as_bytes());

            hasher.update(tx.amount.to_be_bytes());
            hasher.update(tx.nonce.to_be_bytes());

            match &tx.public_key {
                Some(public_key) => {
                    hasher.update([1u8]);
                    hasher.update((public_key.len() as u64).to_be_bytes());
                    hasher.update(public_key);
                }
                None => hasher.update([0u8]),
            }

            match &tx.signature {
                Some(signature) => {
                    hasher.update([1u8]);
                    hasher.update((signature.len() as u64).to_be_bytes());
                    hasher.update(signature);
                }
                None => hasher.update([0u8]),
            }
        }

        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub fn is_valid(&self) -> bool {
        self.hash == self.calculate_hash()
            && self.transactions.iter().all(|tx| tx.is_valid())
    }
}

#[cfg(test)]
mod tests {
    use super::Block;
    use crate::transaction::Transaction;
    use ed25519_dalek::SigningKey;
    use rand_core::OsRng;
    use std::collections::BTreeMap;

    #[test]
    fn changing_transaction_signature_changes_block_hash() {
        let signing_key = SigningKey::generate(&mut OsRng);
        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );

        let mut tx = Transaction::new(sender, "recipient".into(), 10, 0);
        tx.sign(&signing_key);

        let block = Block::new(
            1,
            BTreeMap::new(),
            vec![tx.clone()],
            "previous-hash".into(),
        );

        let original_hash = block.hash.clone();
        tx.signature = Some(vec![0; 64]);

        let tampered_block = Block::new(
            1,
            BTreeMap::new(),
            vec![tx],
            "previous-hash".into(),
        );

        assert_ne!(original_hash, tampered_block.hash);
        assert!(!tampered_block.is_valid());
    }

    #[test]
    fn changing_genesis_allocation_changes_block_hash() {
        let mut allocations = BTreeMap::new();
        allocations.insert("alice".to_string(), 1_000);

        let original = Block::new(
            0,
            allocations.clone(),
            Vec::new(),
            "GENESIS".into(),
        );

        allocations.insert("alice".to_string(), 2_000);

        let changed = Block::new(
            0,
            allocations,
            Vec::new(),
            "GENESIS".into(),
        );

        assert_ne!(original.hash, changed.hash);
    }

    #[test]
    fn modified_block_data_fails_validation() {
        let mut block = Block::new(
            0,
            BTreeMap::new(),
            Vec::new(),
            "GENESIS".into(),
        );

        block.timestamp += 1;

        assert!(!block.is_valid());
    }
}
