//! Where the signed-in session is kept between runs.
//!
//! What is stored: user id, email, refresh token, and the current access
//! token with its expiry. The access token is kept so a restart within its
//! lifetime (one hour) needs no network call; it is short-lived and can be
//! dropped if the platform refuses the size (it is re-obtained by refreshing).
//!
//! Platforms:
//! - Windows: Windows Credential Manager through the `keyring` crate
//!   (`windows-native`), one generic credential per app. Credential Manager
//!   protects it with DPAPI under the user's Windows account.
//! - Android: [`VaultSecretStore`], an entry of the secure-store plugin
//!   sealed with a non-exportable Android Keystore key.
//! - Other platforms (CI only): memory only, so every launch needs a fresh
//!   sign-in.

use std::fmt;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::vault::{Vault, VaultError};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSession {
    pub user_id: Uuid,
    pub email: String,
    pub refresh_token: String,
    #[serde(default)]
    pub access_token: Option<String>,
    /// Unix seconds at which `access_token` expires.
    #[serde(default)]
    pub expires_at: Option<i64>,
}

impl fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredSession")
            .field("user_id", &self.user_id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("secure storage is unavailable: {0}")]
    Unavailable(String),
    #[error("the stored session could not be read: {0}")]
    Corrupt(String),
}

pub trait SecretStore: Send + Sync {
    fn load(&self) -> Result<Option<StoredSession>, SecretError>;
    fn save(&self, session: &StoredSession) -> Result<(), SecretError>;
    /// Removes the stored session; succeeds if there was none.
    fn clear(&self) -> Result<(), SecretError>;
}

/// Keeps the session in memory only (tests, non-Windows desktop).
#[derive(Debug, Default)]
pub struct MemorySecretStore(Mutex<Option<StoredSession>>);

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<StoredSession>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SecretStore for MemorySecretStore {
    fn load(&self) -> Result<Option<StoredSession>, SecretError> {
        Ok(self.slot().clone())
    }

    fn save(&self, session: &StoredSession) -> Result<(), SecretError> {
        *self.slot() = Some(session.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), SecretError> {
        *self.slot() = None;
        Ok(())
    }
}

/// Shares one store between owners (e.g. two session managers in a test).
impl<T: SecretStore + ?Sized> SecretStore for Arc<T> {
    fn load(&self) -> Result<Option<StoredSession>, SecretError> {
        (**self).load()
    }

    fn save(&self, session: &StoredSession) -> Result<(), SecretError> {
        (**self).save(session)
    }

    fn clear(&self) -> Result<(), SecretError> {
        (**self).clear()
    }
}

/// The session as JSON in one [`Vault`] entry (Android Keystore on Android).
/// Vault failures surface as [`SecretError::Unavailable`]; there is no
/// in-memory or plaintext fallback.
pub struct VaultSecretStore {
    vault: Arc<dyn Vault>,
    name: &'static str,
}

impl VaultSecretStore {
    pub fn new(vault: Arc<dyn Vault>, name: &'static str) -> Self {
        Self { vault, name }
    }
}

fn vault_unavailable(err: VaultError) -> SecretError {
    SecretError::Unavailable(err.0)
}

impl SecretStore for VaultSecretStore {
    fn load(&self) -> Result<Option<StoredSession>, SecretError> {
        match self.vault.get(self.name).map_err(vault_unavailable)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|err| SecretError::Corrupt(err.to_string())),
            None => Ok(None),
        }
    }

    fn save(&self, session: &StoredSession) -> Result<(), SecretError> {
        let json = Zeroizing::new(
            serde_json::to_vec(session).map_err(|e| SecretError::Corrupt(e.to_string()))?,
        );
        self.vault.set(self.name, &json).map_err(vault_unavailable)
    }

    fn clear(&self) -> Result<(), SecretError> {
        self.vault.delete(self.name).map_err(vault_unavailable)
    }
}

/// The session store for desktop platforms. Android uses
/// [`VaultSecretStore`] (see `crate::platform`).
#[cfg(not(target_os = "android"))]
pub fn platform_secret_store() -> Arc<dyn SecretStore> {
    #[cfg(windows)]
    {
        Arc::new(keyring_store::KeyringSecretStore::new(
            keyring_store::SERVICE,
            keyring_store::ACCOUNT,
        ))
    }
    #[cfg(not(windows))]
    {
        Arc::new(MemorySecretStore::new())
    }
}

#[cfg(windows)]
pub use keyring_store::{KeyringBlob, KeyringSecretStore};

#[cfg(windows)]
mod keyring_store {
    use super::{SecretError, SecretStore, StoredSession};

    pub const SERVICE: &str = "com.kirk.organizer";
    pub const ACCOUNT: &str = "supabase-session";

    /// One generic credential in Windows Credential Manager holding raw
    /// bytes. Credential Manager protects it with DPAPI under the user's
    /// Windows account. Shared by every secret the app keeps.
    #[derive(Debug, Clone)]
    pub struct KeyringBlob {
        service: String,
        account: String,
    }

    impl KeyringBlob {
        pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
            Self {
                service: service.into(),
                account: account.into(),
            }
        }

        fn entry(&self) -> Result<keyring::Entry, SecretError> {
            keyring::Entry::new(&self.service, &self.account).map_err(unavailable)
        }

        /// The stored bytes, or `None` when there is no credential.
        pub fn read(&self) -> Result<Option<Vec<u8>>, SecretError> {
            match self.entry()?.get_secret() {
                Ok(bytes) => Ok(Some(bytes)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(err) => Err(unavailable(err)),
            }
        }

        pub fn write(&self, bytes: &[u8]) -> Result<(), SecretError> {
            self.entry()?.set_secret(bytes).map_err(unavailable)
        }

        /// Removes the credential; succeeds if there was none.
        pub fn delete(&self) -> Result<(), SecretError> {
            match self.entry()?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(unavailable(err)),
            }
        }
    }

    fn unavailable(err: keyring::Error) -> SecretError {
        SecretError::Unavailable(err.to_string())
    }

    /// The session as JSON in one [`KeyringBlob`].
    #[derive(Debug, Clone)]
    pub struct KeyringSecretStore {
        blob: KeyringBlob,
    }

    impl KeyringSecretStore {
        pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
            Self {
                blob: KeyringBlob::new(service, account),
            }
        }
    }

    impl SecretStore for KeyringSecretStore {
        fn load(&self) -> Result<Option<StoredSession>, SecretError> {
            match self.blob.read()? {
                Some(bytes) => serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|err| SecretError::Corrupt(err.to_string())),
                None => Ok(None),
            }
        }

        fn save(&self, session: &StoredSession) -> Result<(), SecretError> {
            let json =
                serde_json::to_vec(session).map_err(|e| SecretError::Corrupt(e.to_string()))?;
            match self.blob.write(&json) {
                Ok(()) => Ok(()),
                // Credential Manager caps a secret at 2560 bytes; a large access
                // token is dropped and fetched again by refreshing.
                Err(_) if session.access_token.is_some() => {
                    let slim = StoredSession {
                        access_token: None,
                        expires_at: None,
                        ..session.clone()
                    };
                    let json = serde_json::to_vec(&slim)
                        .map_err(|e| SecretError::Corrupt(e.to_string()))?;
                    self.blob.write(&json)
                }
                Err(err) => Err(err),
            }
        }

        fn clear(&self) -> Result<(), SecretError> {
            self.blob.delete()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(access: Option<String>) -> StoredSession {
        StoredSession {
            user_id: Uuid::new_v4(),
            email: "me@example.com".into(),
            refresh_token: "secret-refresh".into(),
            access_token: access,
            expires_at: Some(1_900_000_000),
        }
    }

    #[test]
    fn memory_store_round_trips_and_clears() {
        let store = MemorySecretStore::new();
        assert_eq!(store.load().unwrap(), None);
        let session = sample(Some("secret-access".into()));
        store.save(&session).unwrap();
        assert_eq!(store.load().unwrap(), Some(session));
        store.clear().unwrap();
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    use crate::vault::{MemoryVault, Vault, names};

    #[test]
    fn vault_store_round_trips_and_clears() {
        let vault = Arc::new(MemoryVault::new());
        let store = VaultSecretStore::new(vault.clone(), names::SUPABASE_SESSION);
        assert_eq!(store.load().unwrap(), None);
        let session = sample(Some("x".repeat(4000)));
        store.save(&session).unwrap();
        // No size cap: the access token is kept.
        assert_eq!(
            VaultSecretStore::new(vault.clone(), names::SUPABASE_SESSION)
                .load()
                .unwrap(),
            Some(session)
        );
        store.clear().unwrap();
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn vault_store_reports_failures_and_corrupt_entries() {
        let vault = Arc::new(MemoryVault::new());
        let store = VaultSecretStore::new(vault.clone(), names::SUPABASE_SESSION);
        vault.set(names::SUPABASE_SESSION, b"not json").unwrap();
        assert!(matches!(store.load(), Err(SecretError::Corrupt(_))));

        vault.fail_with(Some("keystore unavailable"));
        assert!(matches!(store.load(), Err(SecretError::Unavailable(_))));
        assert!(matches!(
            store.save(&sample(None)),
            Err(SecretError::Unavailable(_))
        ));
        assert!(matches!(store.clear(), Err(SecretError::Unavailable(_))));
    }

    #[test]
    fn debug_never_prints_tokens() {
        let shown = format!("{:?}", sample(Some("secret-access".into())));
        assert!(!shown.contains("secret"));
    }

    /// Uses the real Windows Credential Manager under a throwaway name.
    #[cfg(windows)]
    #[test]
    fn keyring_store_round_trips_a_realistic_session() {
        let store = KeyringSecretStore::new(
            "com.kirk.organizer.test",
            format!("session-{}", Uuid::new_v4()),
        );
        assert_eq!(store.load().unwrap(), None);
        // A Supabase access token is about 1 KB.
        let session = sample(Some("x".repeat(1100)));
        store.save(&session).unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.user_id, session.user_id);
        assert_eq!(loaded.refresh_token, session.refresh_token);
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        store.clear().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn keyring_store_drops_an_oversized_access_token() {
        let store = KeyringSecretStore::new(
            "com.kirk.organizer.test",
            format!("session-{}", Uuid::new_v4()),
        );
        let session = sample(Some("x".repeat(4000)));
        store.save(&session).unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.access_token, None);
        assert_eq!(loaded.refresh_token, "secret-refresh");
        store.clear().unwrap();
    }
}
