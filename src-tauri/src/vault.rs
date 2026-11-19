//! Port: small named secrets in the platform's secure storage.
//!
//! On Android the [`Vault`] is the local `tauri-plugin-secure-store`
//! (`plugins/secure-store`): values are sealed with a non-exportable AES-GCM
//! key in the Android Keystore. The database key ([`crate::keys`]), the
//! Supabase session ([`crate::sync::secrets`]) and the GitHub token
//! ([`crate::github::tokens`]) each have an adapter over this port, tested
//! against [`MemoryVault`].

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use zeroize::Zeroizing;

/// Entry names, one per secret, so each can be removed on its own.
pub mod names {
    pub const DATABASE_KEY: &str = "database-key";
    pub const SUPABASE_SESSION: &str = "supabase-session";
    pub const GITHUB_TOKEN: &str = "github-token";
}

/// The platform storage failed. There is no fallback: callers surface it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VaultError(pub String);

pub trait Vault: Send + Sync {
    /// The value stored under `name`, or `None` when there is none.
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError>;
    /// Stores `value` durably under `name`, replacing any previous value.
    fn set(&self, name: &str, value: &[u8]) -> Result<(), VaultError>;
    /// Removes `name`; succeeds if there was nothing.
    fn delete(&self, name: &str) -> Result<(), VaultError>;
}

/// A vault in memory (tests, and the fake plugin transport). Can be told to
/// fail every call.
#[derive(Debug, Default)]
pub struct MemoryVault {
    entries: Mutex<HashMap<String, Zeroizing<Vec<u8>>>>,
    fail: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl MemoryVault {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Some(message)`: every later call fails with it. `None`: works again.
    pub fn fail_with(&self, message: Option<&str>) {
        *lock(&self.fail) = message.map(str::to_owned);
    }

    /// The raw stored bytes (tests).
    pub fn raw(&self, name: &str) -> Option<Vec<u8>> {
        lock(&self.entries).get(name).map(|v| v.to_vec())
    }

    fn check(&self) -> Result<(), VaultError> {
        match lock(&self.fail).clone() {
            Some(message) => Err(VaultError(message)),
            None => Ok(()),
        }
    }
}

impl Vault for MemoryVault {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        self.check()?;
        Ok(lock(&self.entries).get(name).cloned())
    }

    fn set(&self, name: &str, value: &[u8]) -> Result<(), VaultError> {
        self.check()?;
        lock(&self.entries).insert(name.to_owned(), Zeroizing::new(value.to_vec()));
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), VaultError> {
        self.check()?;
        lock(&self.entries).remove(name);
        Ok(())
    }
}

/// The Android Keystore-backed vault (`plugins/secure-store`).
#[cfg(target_os = "android")]
pub struct PluginVault<R: tauri::Runtime>(tauri_plugin_secure_store::SecureStore<R>);

#[cfg(target_os = "android")]
impl<R: tauri::Runtime> PluginVault<R> {
    pub fn new(app: &tauri::AppHandle<R>) -> Self {
        use tauri_plugin_secure_store::SecureStoreExt;
        Self(app.secure_store().clone())
    }
}

#[cfg(target_os = "android")]
impl<R: tauri::Runtime> Vault for PluginVault<R> {
    fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        self.0.get(name).map_err(|err| VaultError(err.to_string()))
    }

    fn set(&self, name: &str, value: &[u8]) -> Result<(), VaultError> {
        self.0
            .set(name, value)
            .map_err(|err| VaultError(err.to_string()))
    }

    fn delete(&self, name: &str) -> Result<(), VaultError> {
        self.0
            .delete(name)
            .map_err(|err| VaultError(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_vault_round_trips_deletes_and_fails_on_demand() {
        let vault = MemoryVault::new();
        assert_eq!(vault.get("a").unwrap(), None);
        vault.set("a", b"one").unwrap();
        vault.set("b", b"two").unwrap();
        assert_eq!(vault.get("a").unwrap().unwrap().as_slice(), b"one");
        vault.delete("a").unwrap();
        vault.delete("a").unwrap();
        assert_eq!(vault.get("a").unwrap(), None);
        assert_eq!(vault.raw("b").unwrap(), b"two");

        vault.fail_with(Some("keystore locked"));
        assert_eq!(vault.get("b"), Err(VaultError("keystore locked".into())));
        assert!(vault.set("b", b"x").is_err());
        vault.fail_with(None);
        assert_eq!(vault.raw("b").unwrap(), b"two");
    }
}
