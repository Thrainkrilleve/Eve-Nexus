// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use rand::Rng;
use std::collections::HashMap;
use thiserror::Error;
use zeroize::Zeroizing;

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("VAULT_MASTER_KEYS is missing or malformed")]
    InvalidKeyConfig,
    #[error("Unknown encryption key version: {0}")]
    UnknownKeyVersion(i16),
    #[error("AES-256-GCM encryption failed")]
    EncryptFailed,
    #[error("AES-256-GCM decryption failed")]
    DecryptFailed,
}

/// Envelope-encryption vault for refresh tokens and other secrets.
///
/// Every ciphertext is bound to a caller-supplied context string via AES-GCM associated data
/// (e.g. [`esi_token_aad`]). A ciphertext copied into another row, under another context,
/// fails to decrypt instead of silently yielding someone else's token.
pub struct TokenVault {
    active_version: i16,
    keys: HashMap<i16, Zeroizing<[u8; 32]>>,
}

pub struct EncryptedToken {
    pub key_version: i16,
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
}

/// Associated data binding an ESI refresh token to its character.
pub fn esi_token_aad(character_id: i64) -> Vec<u8> {
    format!("esi_token:{character_id}").into_bytes()
}

impl TokenVault {
    /// Parses VAULT_MASTER_KEYS formatted as "1:<hex32bytes>,2:<hex32bytes>".
    /// The highest key version automatically becomes the active encryption key.
    pub fn from_env_str(raw: &str) -> Result<Self, VaultError> {
        let mut keys = HashMap::new();
        let mut active_version = i16::MIN;

        for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (ver_str, hex_key) = entry.split_once(':').ok_or(VaultError::InvalidKeyConfig)?;

            let version: i16 = ver_str.parse().map_err(|_| VaultError::InvalidKeyConfig)?;
            let bytes =
                Zeroizing::new(hex::decode(hex_key).map_err(|_| VaultError::InvalidKeyConfig)?);
            if bytes.len() != 32 {
                return Err(VaultError::InvalidKeyConfig);
            }

            let mut key_arr = Zeroizing::new([0u8; 32]);
            key_arr.copy_from_slice(&bytes);
            if keys.insert(version, key_arr).is_some() {
                return Err(VaultError::InvalidKeyConfig); // duplicate version
            }
            active_version = active_version.max(version);
        }

        if keys.is_empty() {
            return Err(VaultError::InvalidKeyConfig);
        }

        Ok(Self {
            active_version,
            keys,
        })
    }

    /// Derives a 64-byte purpose-specific subkey from the active master key, so other
    /// subsystems (e.g. private cookies) never reuse the token-encryption key directly.
    /// Rotating the active key invalidates anything sealed with the old subkey.
    pub fn derive_subkey(&self, label: &str) -> Zeroizing<[u8; 64]> {
        use sha2::{Digest, Sha512};
        let master = &self.keys[&self.active_version];
        let mut h = Sha512::new();
        h.update(b"eve-nexus-subkey-v1\0");
        h.update(label.as_bytes());
        h.update(b"\0");
        h.update(&master[..]);
        let mut out = Zeroizing::new([0u8; 64]);
        out.copy_from_slice(&h.finalize());
        out
    }

    fn cipher(&self, version: i16) -> Result<Aes256Gcm, VaultError> {
        let key = self
            .keys
            .get(&version)
            .ok_or(VaultError::UnknownKeyVersion(version))?;
        Aes256Gcm::new_from_slice(&key[..]).map_err(|_| VaultError::InvalidKeyConfig)
    }

    /// Version of the key new secrets are sealed with (the highest listed).
    pub fn active_version(&self) -> i16 {
        self.active_version
    }

    pub fn encrypt(&self, plaintext: &str, aad: &[u8]) -> Result<EncryptedToken, VaultError> {
        self.encrypt_bytes(plaintext.as_bytes(), aad)
    }

    /// Seals raw bytes (OIDC signing keys). Same key and associated-data rules as [`encrypt`].
    pub fn encrypt_bytes(
        &self,
        plaintext: &[u8],
        aad: &[u8],
    ) -> Result<EncryptedToken, VaultError> {
        let cipher = self.cipher(self.active_version)?;

        let mut nonce_bytes = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                &Nonce::from(nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| VaultError::EncryptFailed)?;

        Ok(EncryptedToken {
            key_version: self.active_version,
            ciphertext,
            nonce: nonce_bytes.to_vec(),
        })
    }

    pub fn decrypt(
        &self,
        key_version: i16,
        ciphertext: &[u8],
        nonce: &[u8],
        aad: &[u8],
    ) -> Result<Zeroizing<String>, VaultError> {
        let bytes = self.decrypt_bytes(key_version, ciphertext, nonce, aad)?;
        String::from_utf8(bytes.to_vec())
            .map(Zeroizing::new)
            .map_err(|_| VaultError::DecryptFailed)
    }

    pub fn decrypt_bytes(
        &self,
        key_version: i16,
        ciphertext: &[u8],
        nonce: &[u8],
        aad: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| VaultError::DecryptFailed)?;
        let plaintext = self
            .cipher(key_version)?
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| VaultError::DecryptFailed)?;
        Ok(Zeroizing::new(plaintext))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K1: &str = "1:0000000000000000000000000000000000000000000000000000000000000001";
    const K2: &str = "2:0000000000000000000000000000000000000000000000000000000000000002";

    #[test]
    fn round_trip_and_rotation() {
        let old = TokenVault::from_env_str(K1).unwrap();
        let sealed = old.encrypt("refresh-token", &esi_token_aad(42)).unwrap();
        assert_eq!(sealed.key_version, 1);

        // After rotation, version 2 is active but version 1 ciphertexts still open.
        let rotated = TokenVault::from_env_str(&format!("{K1},{K2}")).unwrap();
        let opened = rotated
            .decrypt(
                sealed.key_version,
                &sealed.ciphertext,
                &sealed.nonce,
                &esi_token_aad(42),
            )
            .unwrap();
        assert_eq!(opened.as_str(), "refresh-token");
        assert_eq!(rotated.encrypt("x", b"").unwrap().key_version, 2);
    }

    #[test]
    fn ciphertext_is_bound_to_character() {
        let v = TokenVault::from_env_str(K1).unwrap();
        let sealed = v.encrypt("refresh-token", &esi_token_aad(42)).unwrap();
        assert!(
            v.decrypt(1, &sealed.ciphertext, &sealed.nonce, &esi_token_aad(43))
                .is_err()
        );
    }

    #[test]
    fn subkey_matches_sha512_vector() {
        // FIPS 180-4 SHA-512 over the domain-separated label. Private cookies and the HR
        // apply MAC are sealed with this, so the bytes must not change with the hasher.
        let vault = TokenVault::from_env_str(K1).unwrap();
        assert_eq!(
            hex::encode(vault.derive_subkey("cookie-private").as_slice()),
            "1ef14e58b8c0815b7d6da9e30d7a5f989ef9f1bf57d0599637f09f74f5e6539fc20000a95eef121790ce3d09983c0dd55b0eb394838703f0cd216fe1a53aaedf"
        );
        assert_eq!(
            hex::encode(vault.derive_subkey("hr-apply").as_slice()),
            "76b23fb8cf15264fab4d2a38fb093efd23a99421de62d8fa52778e64977ff89b445bba67cb34ab660f6786990807ae41ea1facedd2f44e5253ecd06b56f8ed8c"
        );
    }

    #[test]
    fn rejects_bad_config() {
        assert!(TokenVault::from_env_str("").is_err());
        assert!(TokenVault::from_env_str("1:abcd").is_err());
        assert!(TokenVault::from_env_str(&format!("{K1},{K1}")).is_err());
    }
}
