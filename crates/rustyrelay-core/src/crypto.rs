use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use sha2::{Digest, Sha256};

use crate::error::RelayError;

/// Optional authenticated encryption (ChaCha20-Poly1305) for LAN packets
/// when both peers share a pairing PIN/passphrase.
pub struct SessionCipher {
    cipher: ChaCha20Poly1305,
}

impl SessionCipher {
    /// Derives a 256-bit key from a shared PIN/passphrase using SHA-256 with domain separation.
    pub fn from_passphrase(passphrase: &str) -> Result<Self, RelayError> {
        let trimmed = passphrase.trim();
        if trimmed.is_empty() {
            return Err(RelayError::InvalidConfig(
                "encryption passphrase must not be empty".into(),
            ));
        }
        let mut hasher = Sha256::new();
        hasher.update(b"rustyrelay-v1-lan-aead:");
        hasher.update(trimmed.as_bytes());
        let digest = hasher.finalize();
        let key = Key::from_slice(&digest);
        Ok(Self {
            cipher: ChaCha20Poly1305::new(key),
        })
    }

    fn nonce_from_seq(seq: u32, salt: u32) -> Nonce {
        let mut bytes = [0u8; 12];
        bytes[0..4].copy_from_slice(&salt.to_be_bytes());
        bytes[4..8].copy_from_slice(&seq.to_be_bytes());
        *Nonce::from_slice(&bytes)
    }

    /// Encrypts an audio payload with a unique nonce derived from `(salt, seq)`.
    pub fn encrypt(&self, seq: u32, salt: u32, plaintext: &[u8]) -> Result<Vec<u8>, RelayError> {
        let nonce = Self::nonce_from_seq(seq, salt);
        self.cipher
            .encrypt(&nonce, plaintext)
            .map_err(|_| RelayError::Codec("AEAD encryption failed".into()))
    }

    /// Decrypts and authenticates an audio payload. Fails if tampered or wrong PIN.
    pub fn decrypt(&self, seq: u32, salt: u32, ciphertext: &[u8]) -> Result<Vec<u8>, RelayError> {
        let nonce = Self::nonce_from_seq(seq, salt);
        self.cipher
            .decrypt(&nonce, ciphertext)
            .map_err(|_| RelayError::PairRejected("packet authentication failed (wrong PIN or tampered)".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aead_roundtrip_and_tamper_rejection() {
        let cipher = SessionCipher::from_passphrase("482910").expect("valid key");
        let audio = b"rustyrelay-pcm16-sample-frame";
        let ct = cipher.encrypt(7, 1, audio).expect("encrypt");
        assert_ne!(ct.as_slice(), audio);

        let pt = cipher.decrypt(7, 1, &ct).expect("decrypt");
        assert_eq!(pt.as_slice(), audio);

        let mut tampered = ct.clone();
        tampered[0] ^= 0xFF;
        assert!(cipher.decrypt(7, 1, &tampered).is_err());

        let wrong_key = SessionCipher::from_passphrase("000000").expect("key");
        assert!(wrong_key.decrypt(7, 1, &ct).is_err());
    }
}
