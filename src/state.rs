use crate::block::Block;
use crate::transaction::Transaction;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub balance: u128,
    pub nonce: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    accounts: HashMap<String, Account>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StateError {
    InvalidTransaction,
    InsufficientBalance,
    InvalidNonce,
    BalanceOverflow,
    NonceOverflow,
    InvalidGenesis,
    InvalidBlock,
}

impl State {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn balance_of(&self, address: &str) -> u128 {
        self.accounts
            .get(address)
            .map(|account| account.balance)
            .unwrap_or(0)
    }

    pub fn nonce_of(&self, address: &str) -> u64 {
        self.accounts
            .get(address)
            .map(|account| account.nonce)
            .unwrap_or(0)
    }

    pub fn apply_genesis_allocations(
        &mut self,
        allocations: &BTreeMap<String, u128>,
    ) -> Result<(), StateError> {
        if !self.accounts.is_empty() {
            return Err(StateError::InvalidGenesis);
        }

        for (address, amount) in allocations {
            if address.trim().is_empty() || *amount == 0 {
                return Err(StateError::InvalidGenesis);
            }

            self.accounts.insert(
                address.clone(),
                Account {
                    balance: *amount,
                    nonce: 0,
                },
            );
        }

        Ok(())
    }

    pub fn execute(&mut self, tx: &Transaction) -> Result<(), StateError> {
        if !tx.is_valid()
            || tx.sender.trim().is_empty()
            || tx.recipient.trim().is_empty()
            || tx.sender == tx.recipient
            || tx.amount == 0
        {
            return Err(StateError::InvalidTransaction);
        }

        let sender = self.accounts.get(&tx.sender).cloned().unwrap_or_default();

        if tx.nonce != sender.nonce {
            return Err(StateError::InvalidNonce);
        }

        if sender.balance < tx.amount {
            return Err(StateError::InsufficientBalance);
        }

        let recipient = self.accounts.get(&tx.recipient).cloned().unwrap_or_default();

        let recipient_balance = recipient
            .balance
            .checked_add(tx.amount)
            .ok_or(StateError::BalanceOverflow)?;

        let next_nonce = sender
            .nonce
            .checked_add(1)
            .ok_or(StateError::NonceOverflow)?;

        let sender_balance = sender.balance - tx.amount;

        if tx.sender == tx.recipient {
            return Err(StateError::InvalidTransaction);
        }

        self.accounts.insert(
            tx.sender.clone(),
            Account {
                balance: sender_balance,
                nonce: next_nonce,
            },
        );

        self.accounts.insert(
            tx.recipient.clone(),
            Account {
                balance: recipient_balance,
                nonce: recipient.nonce,
            },
        );

        Ok(())
    }

    pub fn replay(chain: &[Block]) -> Result<Self, StateError> {
        let Some(genesis) = chain.first() else {
            return Err(StateError::InvalidGenesis);
        };

        if genesis.index != 0
            || genesis.previous_hash != "GENESIS"
            || !genesis.transactions.is_empty()
            || !genesis.is_valid()
        {
            return Err(StateError::InvalidGenesis);
        }

        let mut state = State::new();
        state.apply_genesis_allocations(&genesis.allocations)?;

        for (index, block) in chain.iter().enumerate().skip(1) {
            let previous = &chain[index - 1];
            let expected_index = previous
                .index
                .checked_add(1)
                .ok_or(StateError::InvalidBlock)?;

            if block.index != expected_index
                || block.previous_hash != previous.hash
                || block.timestamp < previous.timestamp
                || !block.allocations.is_empty()
                || !block.is_valid()
            {
                return Err(StateError::InvalidBlock);
            }

            let mut candidate = state.clone();

            for tx in &block.transactions {
                candidate.execute(tx)?;
            }

            state = candidate;
        }

        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::{State, StateError};
    use crate::block::Block;
    use crate::transaction::Transaction;
    use ed25519_dalek::SigningKey;
    use rand_core::OsRng;
    use std::collections::BTreeMap;

    fn signed_transaction(
        signing_key: &SigningKey,
        recipient: &str,
        amount: u128,
        nonce: u64,
    ) -> Transaction {
        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );

        let mut tx = Transaction::new(sender, recipient.into(), amount, nonce);
        tx.sign(signing_key);
        tx
    }

    #[test]
    fn genesis_allocations_initialize_balances() {
        let mut allocations = BTreeMap::new();
        allocations.insert("alice".to_string(), 1_000);

        let mut state = State::new();
        assert!(state.apply_genesis_allocations(&allocations).is_ok());
        assert_eq!(state.balance_of("alice"), 1_000);
        assert_eq!(state.nonce_of("alice"), 0);
    }

    #[test]
    fn valid_transaction_updates_balances_and_nonce() {
        let signing_key = SigningKey::generate(&mut OsRng);
        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );

        let mut allocations = BTreeMap::new();
        allocations.insert(sender.clone(), 1_000);

        let mut state = State::new();
        state.apply_genesis_allocations(&allocations).unwrap();

        let tx = signed_transaction(&signing_key, "recipient", 250, 0);
        assert!(state.execute(&tx).is_ok());

        assert_eq!(state.balance_of(&sender), 750);
        assert_eq!(state.balance_of("recipient"), 250);
        assert_eq!(state.nonce_of(&sender), 1);
    }

    #[test]
    fn insufficient_balance_does_not_mutate_state() {
        let signing_key = SigningKey::generate(&mut OsRng);
        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );

        let mut allocations = BTreeMap::new();
        allocations.insert(sender.clone(), 10);

        let mut state = State::new();
        state.apply_genesis_allocations(&allocations).unwrap();

        let before = state.clone();
        let tx = signed_transaction(&signing_key, "recipient", 100, 0);

        assert_eq!(state.execute(&tx), Err(StateError::InsufficientBalance));
        assert_eq!(state, before);
    }

    #[test]
    fn replay_reconstructs_state_from_genesis_and_blocks() {
        let signing_key = SigningKey::generate(&mut OsRng);
        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );

        let mut allocations = BTreeMap::new();
        allocations.insert(sender.clone(), 1_000);

        let genesis = Block::new(
            0,
            allocations,
            Vec::new(),
            "GENESIS".into(),
        );

        let tx = signed_transaction(&signing_key, "recipient", 200, 0);
        let block = Block::new(
            1,
            BTreeMap::new(),
            vec![tx],
            genesis.hash.clone(),
        );

        let replayed = State::replay(&[genesis, block]).unwrap();

        assert_eq!(replayed.balance_of(&sender), 800);
        assert_eq!(replayed.balance_of("recipient"), 200);
        assert_eq!(replayed.nonce_of(&sender), 1);
    }
}
