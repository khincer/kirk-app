//! Where the GitHub token is kept between runs: a separate secure-storage
//! entry from the Supabase session, so each can be removed on its own.
//!
//! - Windows: Windows Credential Manager (`com.kirk.organizer` /
//!   `github-token`), through the shared [`crate::sync::KeyringBlob`].
//! - Android: [`VaultTokenStore`] (`github-token` in the secure-store
//!   plugin, sealed by the Android Keystore).
//! - Other platforms (CI only): memory only, so every launch needs a new
//!   connect.
//!
//! The token is never written to SQLite or Supabase.

use std::sync::{Arc, Mutex};

use zeroize::Zeroizing;

use super::model::GitHubToken;
use crate::sync::SecretError;
use crate::vault::{Vault, VaultError};

pub const SERVICE: &str = "com.kirk.organizer";
pub const ACCOUNT: &str = "github-token";

pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<GitHubToken>, SecretError>;
    fn save(&self, token: &GitHubToken) -> Result<(), SecretError>;
    /// Removes the stored token; succeeds if there was none.
    fn clear(&self) -> Result<(), SecretError>;
}

/// Keeps the token in memory only (tests, non-Windows platforms for now).
#[derive(Debug, Default)]
pub struct MemoryTokenStore(Mutex<Option<GitHubToken>>);

impl MemoryTokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<GitHubToken>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<GitHubToken>, SecretError> {
        Ok(self.slot().clone())
    }

    fn save(&self, token: &GitHubToken) -> Result<(), SecretError> {
        *self.slot() = Some(token.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), SecretError> {
        *self.slot() = None;
        Ok(())
    }
}

impl<T: TokenStore + ?Sized> TokenStore for Arc<T> {
    fn load(&self) -> Result<Option<GitHubToken>, SecretError> {
        (**self).load()
    }

    fn save(&self, token: &GitHubToken) -> Result<(), SecretError> {
        (**self).save(token)
    }

    fn clear(&self) -> Result<(), SecretError> {
        (**self).clear()
    }
}

/// The token as JSON in one [`Vault`] entry (Android Keystore on Android).
/// Vault failures are errors, never a plaintext fallback.
pub struct VaultTokenStore {
    vault: Arc<dyn Vault>,
    name: &'static str,
}

impl VaultTokenStore {
    pub fn new(vault: Arc<dyn Vault>, name: &'static str) -> Self {
        Self { vault, name }
    }
}

fn vault_unavailable(err: VaultError) -> SecretError {
    SecretError::Unavailable(err.0)
}

impl TokenStore for VaultTokenStore {
    fn load(&self) -> Result<Option<GitHubToken>, SecretError> {
        match self.vault.get(self.name).map_err(vault_unavailable)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|err| SecretError::Corrupt(err.to_string())),
            None => Ok(None),
        }
    }

    fn save(&self, token: &GitHubToken) -> Result<(), SecretError> {
        let json = Zeroizing::new(
            serde_json::to_vec(token).map_err(|e| SecretError::Corrupt(e.to_string()))?,
        );
        self.vault.set(self.name, &json).map_err(vault_unavailable)
    }

    fn clear(&self) -> Result<(), SecretError> {
        self.vault.delete(self.name).map_err(vault_unavailable)
    }
}

/// The token store for desktop platforms. Android uses [`VaultTokenStore`]
/// (see `crate::platform`).
#[cfg(not(target_os = "android"))]
pub fn platform_token_store() -> Arc<dyn TokenStore> {
    #[cfg(windows)]
    {
        Arc::new(KeyringTokenStore::new(SERVICE, ACCOUNT))
    }
    #[cfg(not(windows))]
    {
        Arc::new(MemoryTokenStore::new())
    }
}

/// The token as JSON in one Credential Manager entry.
#[cfg(windows)]
#[derive(Debug, Clone)]
pub struct KeyringTokenStore(crate::sync::KeyringBlob);

#[cfg(windows)]
impl KeyringTokenStore {
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self(crate::sync::KeyringBlob::new(service, account))
    }
}

#[cfg(windows)]
impl TokenStore for KeyringTokenStore {
    fn load(&self) -> Result<Option<GitHubToken>, SecretError> {
        match self.0.read()? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|err| SecretError::Corrupt(err.to_string())),
            None => Ok(None),
        }
    }

    fn save(&self, token: &GitHubToken) -> Result<(), SecretError> {
        let json = serde_json::to_vec(token).map_err(|e| SecretError::Corrupt(e.to_string()))?;
        self.0.write(&json)
    }

    fn clear(&self) -> Result<(), SecretError> {
        self.0.delete()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> GitHubToken {
        GitHubToken {
            access_token: "ghu_secret".into(),
            refresh_token: Some("ghr_secret".into()),
            expires_at: Some(1_900_000_000),
            refresh_expires_at: Some(1_915_000_000),
            login: Some("octocat".into()),
        }
    }

    #[test]
    fn memory_store_round_trips_and_clears() {
        let store = MemoryTokenStore::new();
        assert_eq!(store.load().unwrap(), None);
        store.save(&sample()).unwrap();
        assert_eq!(store.load().unwrap(), Some(sample()));
        store.clear().unwrap();
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn vault_store_round_trips_clears_and_reports_failures() {
        use crate::vault::{MemoryVault, Vault, names};

        let vault = Arc::new(MemoryVault::new());
        let store = VaultTokenStore::new(vault.clone(), names::GITHUB_TOKEN);
        assert_eq!(store.load().unwrap(), None);
        store.save(&sample()).unwrap();
        assert_eq!(store.load().unwrap(), Some(sample()));
        // Its own entry: the Supabase session is untouched by a clear.
        vault.set(names::SUPABASE_SESSION, b"{}").unwrap();
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        assert!(vault.raw(names::SUPABASE_SESSION).is_some());

        vault.set(names::GITHUB_TOKEN, b"garbage").unwrap();
        assert!(matches!(store.load(), Err(SecretError::Corrupt(_))));
        vault.fail_with(Some("keystore unavailable"));
        assert!(matches!(store.load(), Err(SecretError::Unavailable(_))));
        assert!(matches!(
            store.save(&sample()),
            Err(SecretError::Unavailable(_))
        ));
    }

    #[test]
    fn the_entry_is_separate_from_the_supabase_session() {
        assert_eq!((SERVICE, ACCOUNT), ("com.kirk.organizer", "github-token"));
    }

    /// Uses the real Windows Credential Manager under a throwaway name.
    #[cfg(windows)]
    #[test]
    fn keyring_store_round_trips() {
        let store = KeyringTokenStore::new(
            "com.kirk.organizer.test",
            format!("github-{}", uuid::Uuid::new_v4()),
        );
        assert_eq!(store.load().unwrap(), None);
        store.save(&sample()).unwrap();
        assert_eq!(store.load().unwrap(), Some(sample()));
        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
    }
}
