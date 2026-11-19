//! The database encryption key and the port that keeps it between runs.
//!
//! The key is 32 random bytes from the OS CSPRNG, applied to SQLCipher as a
//! raw key (no passphrase derivation). Where it is kept, and how it is
//! protected, is up to the platform adapter (see `crate::keys`).

use std::fmt;
use std::sync::Mutex;

use zeroize::{Zeroize, Zeroizing};

/// Length of a raw SQLCipher key in bytes.
pub const KEY_LEN: usize = 32;

/// Key for an encrypted database. `Debug` never shows it, and its bytes are
/// overwritten when it is dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct EncryptionKey {
    bytes: [u8; KEY_LEN],
}

impl EncryptionKey {
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self { bytes }
    }

    /// `None` unless `bytes` is exactly [`KEY_LEN`] long.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        Some(Self::from_bytes(bytes.try_into().ok()?))
    }

    /// A new key from the operating system's CSPRNG.
    pub fn generate() -> Result<Self, KeyError> {
        let mut bytes = [0u8; KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|err| KeyError::Random(err.to_string()))?;
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.bytes
    }

    /// The SQLCipher raw-key form `x'<64 hex digits>'` (hex only, so it is
    /// safe to splice into a `PRAGMA key` statement).
    pub(crate) fn raw_key_literal(&self) -> Zeroizing<String> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = Zeroizing::new(String::with_capacity(KEY_LEN * 2 + 3));
        out.push_str("x'");
        for byte in self.bytes {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        out.push('\'');
        out
    }
}

impl Drop for EncryptionKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EncryptionKey(<redacted>)")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("the key storage is unavailable: {0}")]
    Unavailable(String),
    #[error("the stored database key could not be read: {0}")]
    Corrupt(String),
    #[error("could not generate a database key: {0}")]
    Random(String),
}

/// Keeps the database key between runs.
pub trait KeyStore: Send + Sync {
    /// The stored key, or `None` when there is none yet.
    fn load(&self) -> Result<Option<EncryptionKey>, KeyError>;
    /// Stores `key` durably, replacing any previous one.
    fn save(&self, key: &EncryptionKey) -> Result<(), KeyError>;
    /// Removes the stored key; succeeds if there was none.
    fn delete(&self) -> Result<(), KeyError>;

    /// The stored key, or a new random one that is stored first.
    fn load_or_create(&self) -> Result<EncryptionKey, KeyError> {
        if let Some(key) = self.load()? {
            return Ok(key);
        }
        let key = EncryptionKey::generate()?;
        self.save(&key)?;
        Ok(key)
    }
}

/// Keeps the key in memory only (tests).
#[derive(Debug, Default)]
pub struct MemoryKeyStore(Mutex<Option<EncryptionKey>>);

impl MemoryKeyStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<EncryptionKey>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl KeyStore for MemoryKeyStore {
    fn load(&self) -> Result<Option<EncryptionKey>, KeyError> {
        Ok(self.slot().clone())
    }

    fn save(&self, key: &EncryptionKey) -> Result<(), KeyError> {
        *self.slot() = Some(key.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyError> {
        *self.slot() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let key = EncryptionKey::from_bytes([7; KEY_LEN]);
        assert_eq!(format!("{key:?}"), "EncryptionKey(<redacted>)");
    }

    #[test]
    fn generated_keys_are_random_and_full_length() {
        let a = EncryptionKey::generate().unwrap();
        let b = EncryptionKey::generate().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.as_bytes().len(), KEY_LEN);
    }

    #[test]
    fn raw_key_literal_is_hex() {
        let mut bytes = [0u8; KEY_LEN];
        bytes[0] = 0xab;
        bytes[31] = 0x01;
        let literal = EncryptionKey::from_bytes(bytes).raw_key_literal();
        assert_eq!(literal.len(), 67);
        assert!(literal.starts_with("x'ab00"));
        assert!(literal.ends_with("01'"));
    }

    #[test]
    fn from_slice_requires_exact_length() {
        assert!(EncryptionKey::from_slice(&[1; 31]).is_none());
        assert!(EncryptionKey::from_slice(&[1; 33]).is_none());
        assert!(EncryptionKey::from_slice(&[1; 32]).is_some());
    }

    #[test]
    fn memory_store_creates_once_and_deletes() {
        let store = MemoryKeyStore::new();
        assert!(store.load().unwrap().is_none());
        let key = store.load_or_create().unwrap();
        assert_eq!(store.load_or_create().unwrap(), key);
        store.delete().unwrap();
        store.delete().unwrap();
        assert!(store.load().unwrap().is_none());
        assert_ne!(store.load_or_create().unwrap(), key);
    }
}
