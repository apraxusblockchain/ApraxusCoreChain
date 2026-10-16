use crate::transaction::Transaction;
use std::collections::HashSet;

const DEFAULT_MAX_TRANSACTIONS: usize = 10_000;

#[derive(Debug, PartialEq, Eq)]
pub enum MempoolError {
    InvalidTransaction,
    DuplicateTransaction,
    DuplicateNonce,
    CapacityReached,
}

#[derive(Debug)]
pub struct Mempool {
    transactions: Vec<Transaction>,
    transaction_ids: HashSet<String>,
    max_transactions: usize,
}

impl Default for Mempool {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_TRANSACTIONS)
    }
}

impl Mempool {
    pub fn new(max_transactions: usize) -> Self {
        Self {
            transactions: Vec::new(),
            transaction_ids: HashSet::new(),
            max_transactions,
        }
    }

    fn transaction_id(tx: &Transaction) -> String {
        let mut bytes = tx.signing_payload();

        if let Some(public_key) = &tx.public_key {
            bytes.extend_from_slice(&(public_key.len() as u64).to_be_bytes());
            bytes.extend_from_slice(public_key);
        }

        if let Some(signature) = &tx.signature {
            bytes.extend_from_slice(&(signature.len() as u64).to_be_bytes());
            bytes.extend_from_slice(signature);
        }

        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub fn submit(&mut self, tx: Transaction) -> Result<(), MempoolError> {
        if !tx.is_valid() {
            return Err(MempoolError::InvalidTransaction);
        }

        if self.transactions.len() >= self.max_transactions {
            return Err(MempoolError::CapacityReached);
        }

        let id = Self::transaction_id(&tx);

        if self.transaction_ids.contains(&id) {
            return Err(MempoolError::DuplicateTransaction);
        }

        if self.transactions.iter().any(|existing| {
            existing.sender == tx.sender && existing.nonce == tx.nonce
        }) {
            return Err(MempoolError::DuplicateNonce);
        }

        self.transaction_ids.insert(id);
        self.transactions.push(tx);

        Ok(())
    }

    pub fn pending(&self) -> Vec<Transaction> {
        let mut transactions = self.transactions.clone();

        transactions.sort_by(|a, b| {
            a.sender
                .cmp(&b.sender)
                .then_with(|| a.nonce.cmp(&b.nonce))
        });

        transactions
    }

    pub fn len(&self) -> usize {
        self.transactions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
    }

    pub fn remove_included(&mut self, included: &[Transaction]) {
        let included_ids: HashSet<String> =
            included.iter().map(Self::transaction_id).collect();

        self.transactions
            .retain(|tx| !included_ids.contains(&Self::transaction_id(tx)));

        self.transaction_ids = self
            .transactions
            .iter()
            .map(Self::transaction_id)
            .collect();
    }
}
