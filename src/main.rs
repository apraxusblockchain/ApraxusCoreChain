use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
struct Transaction {
    sender: String,
    recipient: String,
    amount: u128,
    nonce: u64,
}

#[derive(Debug)]
struct Block {
    index: u64,
    timestamp: u64,
    transactions: Vec<Transaction>,
    previous_hash: String,
    hash: String,
}

impl Block {
    fn new(
        index: u64,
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
            transactions,
            previous_hash,
            hash: String::new(),
        };

        block.hash = block.calculate_hash();
        block
    }

    fn calculate_hash(&self) -> String {
        let mut hasher = Sha256::new();

        hasher.update(self.index.to_be_bytes());
        hasher.update(self.timestamp.to_be_bytes());

        hasher.update((self.previous_hash.len() as u64).to_be_bytes());
        hasher.update(self.previous_hash.as_bytes());

        hasher.update((self.transactions.len() as u64).to_be_bytes());

        for tx in &self.transactions {
            hasher.update((tx.sender.len() as u64).to_be_bytes());
            hasher.update(tx.sender.as_bytes());

            hasher.update((tx.recipient.len() as u64).to_be_bytes());
            hasher.update(tx.recipient.as_bytes());

            hasher.update(tx.amount.to_be_bytes());
            hasher.update(tx.nonce.to_be_bytes());
        }

        let digest = hasher.finalize();

        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn is_valid(&self) -> bool {
        self.hash == self.calculate_hash()
    }
}

fn main() {
    let genesis = Block::new(0, Vec::new(), String::from("GENESIS"));

    println!("=== Apraxus Chain: Local Prototype ===");
    println!("Block index: {}", genesis.index);
    println!("Timestamp: {}", genesis.timestamp);
    println!("Transactions: {}", genesis.transactions.len());
    println!("Previous hash: {}", genesis.previous_hash);
    println!("Block hash: {}", genesis.hash);
    println!("Hash validation: {}", genesis.is_valid());
}
