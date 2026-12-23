//! Encryption of secrets kept in the database (TOTP seeds), with a key derived
//! from the server key file, so a database dump alone does not reveal them.

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct Vault(Aes256Gcm);

impl Vault {
    pub fn new(server_secret: &[u8]) -> Self {
        let key = Sha256::new_with_prefix(b"lightmon at-rest v1")
            .chain_update(server_secret)
            .finalize();
        Self(Aes256Gcm::new_from_slice(&key).expect("32-byte key"))
    }

    /// `owner` binds the ciphertext to one row: copying it elsewhere fails.
    pub fn seal(&self, owner: i64, plain: &[u8]) -> Vec<u8> {
        let nonce: [u8; 12] = rand::random();
        let payload = Payload {
            msg: plain,
            aad: &owner.to_be_bytes(),
        };
        let sealed = self
            .0
            .encrypt(&Nonce::from(nonce), payload)
            .expect("in-memory encryption");
        [nonce.as_slice(), &sealed].concat()
    }

    pub fn open(&self, owner: i64, data: &[u8]) -> Option<Vec<u8>> {
        let (nonce, sealed) = data.split_at_checked(12)?;
        let nonce: [u8; 12] = nonce.try_into().ok()?;
        let payload = Payload {
            msg: sealed,
            aad: &owner.to_be_bytes(),
        };
        self.0.decrypt(&Nonce::from(nonce), payload).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::Vault;

    #[test]
    fn opens_only_with_the_same_key_and_owner() {
        let vault = Vault::new(b"server key");
        let sealed = vault.seal(7, b"seed");
        assert_eq!(vault.open(7, &sealed).as_deref(), Some(&b"seed"[..]));
        assert_eq!(vault.open(8, &sealed), None);
        assert_eq!(Vault::new(b"other key").open(7, &sealed), None);
        assert_eq!(vault.open(7, b"short"), None);
    }
}
