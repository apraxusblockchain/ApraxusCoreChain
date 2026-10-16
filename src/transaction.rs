use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub sender: String,
    pub recipient: String,
    pub amount: u128,
    pub nonce: u64,
    pub public_key: Option<Vec<u8>>,
    pub signature: Option<Vec<u8>>,
}

impl Transaction {
    pub fn new(
        sender: String,
        recipient: String,
        amount: u128,
        nonce: u64,
    ) -> Self {
        Self {
            sender,
            recipient,
            amount,
            nonce,
            public_key: None,
            signature: None,
        }
    }

    pub fn address_from_public_key(public_key: &[u8]) -> String {
        let digest = Sha256::digest(public_key);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn sender_matches_public_key(&self) -> bool {
        let Some(public_key) = &self.public_key else {
            return false;
        };

        self.sender == Self::address_from_public_key(public_key)
    }

    /// Returns the canonical transaction signing payload for this prototype.
    ///
    /// The domain tag prevents these bytes from being confused with payloads
    /// belonging to unrelated Apraxus protocol messages.
    pub fn signing_payload(&self) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"APRAXUS_CORE_TX_V1");

        payload.extend_from_slice(&(self.sender.len() as u64).to_be_bytes());
        payload.extend_from_slice(self.sender.as_bytes());

        payload.extend_from_slice(&(self.recipient.len() as u64).to_be_bytes());
        payload.extend_from_slice(self.recipient.as_bytes());

        payload.extend_from_slice(&self.amount.to_be_bytes());
        payload.extend_from_slice(&self.nonce.to_be_bytes());

        payload
    }

    pub fn sign(&mut self, signing_key: &SigningKey) {
        let verifying_key = signing_key.verifying_key();

        self.public_key = Some(verifying_key.to_bytes().to_vec());

        let signature = signing_key.sign(&self.signing_payload());
        self.signature = Some(signature.to_bytes().to_vec());
    }

    pub fn verify_signature(&self) -> bool {
        let Some(public_key_bytes) = &self.public_key else {
            return false;
        };

        let Some(signature_bytes) = &self.signature else {
            return false;
        };

        let Ok(public_key_array) = <[u8; 32]>::try_from(public_key_bytes.as_slice()) else {
            return false;
        };

        let Ok(signature_array) = <[u8; 64]>::try_from(signature_bytes.as_slice()) else {
            return false;
        };

        let Ok(verifying_key) = VerifyingKey::from_bytes(&public_key_array) else {
            return false;
        };

        let signature = Signature::from_bytes(&signature_array);

        verifying_key
            .verify(&self.signing_payload(), &signature)
            .is_ok()
    }

    pub fn is_valid(&self) -> bool {
        !self.sender.trim().is_empty()
            && !self.recipient.trim().is_empty()
            && self.sender != self.recipient
            && self.amount > 0
            && self.verify_signature()
            && self.sender_matches_public_key()
    }
}

#[cfg(test)]
mod tests {
    use super::Transaction;
    use ed25519_dalek::SigningKey;
    use rand_core::OsRng;

    #[test]
    fn signed_transaction_verifies() {
        let signing_key = SigningKey::generate(&mut OsRng);

        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );
        let mut tx = Transaction::new(
            sender,
            "bob".into(),
            100,
            0,
        );

        tx.sign(&signing_key);

        assert!(tx.verify_signature());
        assert!(tx.is_valid());
    }

    #[test]
    fn modified_transaction_fails_signature_verification() {
        let signing_key = SigningKey::generate(&mut OsRng);

        let sender = Transaction::address_from_public_key(
            &signing_key.verifying_key().to_bytes(),
        );
        let mut tx = Transaction::new(
            sender,
            "bob".into(),
            100,
            0,
        );

        tx.sign(&signing_key);
        tx.amount = 500;

        assert!(!tx.verify_signature());
        assert!(!tx.is_valid());
    }

    #[test]
    fn unsigned_transaction_is_invalid() {
        let tx = Transaction::new(
            "alice".into(),
            "bob".into(),
            100,
            0,
        );

        assert!(!tx.is_valid());
    }
}
