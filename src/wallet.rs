use argon2::Argon2;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use ed25519_dalek::SigningKey;
use getrandom::fill as secure_random;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use zeroize::Zeroize;

const WALLET_VERSION: u32 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

#[derive(Debug)]
pub enum WalletError {
    Io(std::io::Error),
    Serialization(serde_json::Error),
    Randomness,
    InvalidWallet,
    Encryption,
}

impl std::fmt::Display for WalletError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "wallet I/O error: {error}"),
            Self::Serialization(error) => write!(f, "wallet serialization error: {error}"),
            Self::Randomness => write!(f, "secure randomness generation failed"),
            Self::InvalidWallet => write!(f, "invalid or unsupported wallet file"),
            Self::Encryption => write!(f, "wallet decryption failed; check password or file integrity"),
        }
    }
}

impl std::error::Error for WalletError {}

impl From<std::io::Error> for WalletError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for WalletError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedWallet {
    version: u32,
    salt: Vec<u8>,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

pub struct Wallet {
    signing_key: SigningKey,
}

impl Wallet {
    pub fn generate() -> Result<Self, WalletError> {
        let mut secret = [0u8; 32];
        secure_random(&mut secret).map_err(|_| WalletError::Randomness)?;

        let signing_key = SigningKey::from_bytes(&secret);

        secret.zeroize();

        Ok(Self { signing_key })
    }

    pub fn from_secret_bytes(secret: &[u8; 32]) -> Self {
        Self {
            signing_key: SigningKey::from_bytes(secret),
        }
    }

    pub fn address(&self) -> String {
        let public_key = self.signing_key.verifying_key().to_bytes();
        let digest = Sha256::digest(public_key);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn signing_key(&self) -> &SigningKey {
        &self.signing_key
    }

    pub fn save_encrypted(
        &self,
        path: impl AsRef<Path>,
        password: &[u8],
    ) -> Result<(), WalletError> {
        if password.is_empty() {
            return Err(WalletError::InvalidWallet);
        }

        let mut salt = vec![0u8; SALT_LEN];
        let mut nonce_bytes = vec![0u8; NONCE_LEN];

        secure_random(&mut salt).map_err(|_| WalletError::Randomness)?;
        secure_random(&mut nonce_bytes).map_err(|_| WalletError::Randomness)?;

        let mut derived_key = [0u8; KEY_LEN];

        Argon2::default()
            .hash_password_into(password, &salt, &mut derived_key)
            .map_err(|_| WalletError::Encryption)?;

        let cipher = ChaCha20Poly1305::new_from_slice(&derived_key)
            .map_err(|_| WalletError::Encryption)?;

        let secret = self.signing_key.to_bytes();
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &secret,
                    aad: &WALLET_VERSION.to_be_bytes(),
                },
            )
            .map_err(|_| WalletError::Encryption)?;

        derived_key.zeroize();

        let wallet = EncryptedWallet {
            version: WALLET_VERSION,
            salt,
            nonce: nonce_bytes,
            ciphertext,
        };

        let path = path.as_ref();

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let temporary_path = path.with_extension("wallet.tmp");
        let file = File::create(&temporary_path)?;
        let mut writer = BufWriter::new(file);

        serde_json::to_writer_pretty(&mut writer, &wallet)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);

        fs::rename(temporary_path, path)?;

        Ok(())
    }

    pub fn load_encrypted(
        path: impl AsRef<Path>,
        password: &[u8],
    ) -> Result<Self, WalletError> {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        let wallet: EncryptedWallet = serde_json::from_reader(reader)?;

        if wallet.version != WALLET_VERSION
            || wallet.salt.len() != SALT_LEN
            || wallet.nonce.len() != NONCE_LEN
        {
            return Err(WalletError::InvalidWallet);
        }

        let mut derived_key = [0u8; KEY_LEN];

        Argon2::default()
            .hash_password_into(password, &wallet.salt, &mut derived_key)
            .map_err(|_| WalletError::Encryption)?;

        let cipher = ChaCha20Poly1305::new_from_slice(&derived_key)
            .map_err(|_| WalletError::Encryption)?;

        let secret = cipher
            .decrypt(
                Nonce::from_slice(&wallet.nonce),
                Payload {
                    msg: &wallet.ciphertext,
                    aad: &wallet.version.to_be_bytes(),
                },
            )
            .map_err(|_| WalletError::Encryption)?;

        derived_key.zeroize();

        let secret_array: [u8; 32] = secret
            .as_slice()
            .try_into()
            .map_err(|_| WalletError::InvalidWallet)?;

        let signing_key = SigningKey::from_bytes(&secret_array);

        let mut secret = secret;
        secret.zeroize();
        let mut secret_array = secret_array;
        secret_array.zeroize();

        Ok(Self { signing_key })
    }
}

#[cfg(test)]
mod tests {
    use super::Wallet;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_wallet_path() -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        std::env::temp_dir().join(format!(
            "apraxus-wallet-{}-{unique}.wallet",
            std::process::id()
        ))
    }

    #[test]
    fn encrypted_wallet_round_trip_preserves_address() {
        let path = temporary_wallet_path();
        let wallet = Wallet::generate().unwrap();
        let original_address = wallet.address();

        wallet.save_encrypted(&path, b"test-only-password").unwrap();

        let restored =
            Wallet::load_encrypted(&path, b"test-only-password").unwrap();

        assert_eq!(restored.address(), original_address);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn encrypted_wallet_rejects_wrong_password() {
        let path = temporary_wallet_path();
        let wallet = Wallet::generate().unwrap();

        wallet.save_encrypted(&path, b"correct-test-password").unwrap();

        assert!(
            Wallet::load_encrypted(&path, b"incorrect-test-password").is_err()
        );

        let _ = fs::remove_file(path);
    }
}
