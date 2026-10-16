use crate::block::Block;
use crate::state::{State, StateError};
use crate::transaction::Transaction;
use crate::mempool::Mempool;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct Blockchain {
    pub chain: Vec<Block>,
    state: State,
}

impl Blockchain {
    pub fn new() -> Self {
        Self::with_allocations(BTreeMap::new()).expect("Empty genesis allocations are valid")
    }

    pub fn with_allocations(
        allocations: BTreeMap<String, u128>,
    ) -> Result<Self, StateError> {
        let mut state = State::new();
        state.apply_genesis_allocations(&allocations)?;

        let genesis = Block::new(
            0,
            allocations,
            Vec::new(),
            String::from("GENESIS"),
        );

        Ok(Self {
            chain: vec![genesis],
            state,
        })
    }

    pub fn load(
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, crate::storage::StorageError> {
        let (chain, state) = crate::storage::load_chain(path)?;
        Ok(Self { chain, state })
    }

    pub fn save(
        &self,
        path: impl AsRef<std::path::Path>,
    ) -> Result<(), crate::storage::StorageError> {
        if !self.is_valid() {
            return Err(crate::storage::StorageError::InvalidSnapshot);
        }

        crate::storage::save_chain(path, &self.chain, &self.state)
    }

    pub fn latest_block(&self) -> &Block {
        self.chain
            .last()
            .expect("Blockchain must contain a genesis block")
    }

    pub fn balance_of(&self, address: &str) -> u128 {
        self.state.balance_of(address)
    }

    pub fn nonce_of(&self, address: &str) -> u64 {
        self.state.nonce_of(address)
    }

    pub fn add_block(
        &mut self,
        transactions: Vec<Transaction>,
    ) -> Result<(), StateError> {
        let mut candidate_state = self.state.clone();

        for tx in &transactions {
            candidate_state.execute(tx)?;
        }

        let previous = self.latest_block();
        let next_index = previous
            .index
            .checked_add(1)
            .ok_or(StateError::NonceOverflow)?;

        let next_block = Block::new(
            next_index,
            BTreeMap::new(),
            transactions,
            previous.hash.clone(),
        );

        self.chain.push(next_block);
        self.state = candidate_state;

        Ok(())
    }


    /// Includes executable pending transactions in a new block.
    /// Transactions that cannot currently execute remain in the mempool.
    pub fn produce_block_from_mempool(
        &mut self,
        mempool: &mut Mempool,
        max_transactions: usize,
    ) -> Result<usize, StateError> {
        let mut candidate_state = self.state.clone();
        let mut included = Vec::new();

        for tx in mempool.pending() {
            if included.len() >= max_transactions {
                break;
            }

            let mut next_state = candidate_state.clone();
            if next_state.execute(&tx).is_ok() {
                candidate_state = next_state;
                included.push(tx);
            }
        }

        if included.is_empty() {
            return Ok(0);
        }

        self.add_block(included.clone())?;
        mempool.remove_included(&included);

        Ok(included.len())
    }

    /// Replaces the local chain only when the candidate is fully valid
    /// and shares the same genesis block.
    pub fn replace_chain(
        &mut self,
        candidate: Vec<Block>,
    ) -> Result<bool, StateError> {
        if candidate.len() <= self.chain.len() {
            return Ok(false);
        }

        if candidate.first().map(|block| &block.hash)
            != self.chain.first().map(|block| &block.hash)
        {
            return Err(StateError::InvalidGenesis);
        }

        let candidate_state = State::replay(&candidate)?;

        self.chain = candidate;
        self.state = candidate_state;

        Ok(true)
    }

    pub fn is_valid(&self) -> bool {
        if self.chain.is_empty() {
            return false;
        }

        for (index, block) in self.chain.iter().enumerate() {
            if block.index != index as u64 || !block.is_valid() {
                return false;
            }

            if index == 0 {
                if block.previous_hash != "GENESIS"
                    || !block.transactions.is_empty()
                {
                    return false;
                }
            } else {
                let previous = &self.chain[index - 1];

                if block.index != previous.index.saturating_add(1)
                    || block.previous_hash != previous.hash
                    || block.timestamp < previous.timestamp
                    || !block.allocations.is_empty()
                {
                    return false;
                }
            }
        }

        match State::replay(&self.chain) {
            Ok(replayed_state) => replayed_state == self.state,
            Err(_) => false,
        }
    }
}
