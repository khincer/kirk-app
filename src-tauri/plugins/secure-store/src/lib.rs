//! Small secrets (the database key, session tokens) kept on Android with a
//! non-exportable AES-256-GCM key in the Android Keystore.
//!
//! The Kotlin side (`android/src/main/java/SecureStorePlugin.kt`) encrypts
//! each value with that key and keeps only the ciphertext, in app-private
//! `SharedPreferences`. Values never leave the device in plaintext and are
//! not written to disk unwrapped. Every call blocks until the Kotlin side
//! answers; call it from a worker or setup thread, not the Android UI thread.
//!
//! Only Android is implemented. On other targets the crate is empty, and the
//! app depends on it only for `target_os = "android"`.

#![cfg(target_os = "android")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{Manager, Runtime};
use zeroize::Zeroizing;

const PLUGIN_IDENTIFIER: &str = "com.kirk.securestore";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The Kotlin side failed (Keystore unavailable, decryption failed, the
    /// stored value was tampered with, ...).
    #[error("secure storage failed: {0}")]
    Plugin(String),
    #[error("secure storage returned a malformed value: {0}")]
    Malformed(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Handle to the Kotlin plugin. Cheap to clone.
pub struct SecureStore<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> Clone for SecureStore<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

#[derive(Serialize)]
struct Name<'a> {
    name: &'a str,
}

#[derive(Serialize)]
struct Entry<'a> {
    name: &'a str,
    /// Base64 (standard, padded).
    value: &'a str,
}

#[derive(Deserialize)]
struct Value {
    value: Option<String>,
}

fn plugin(err: impl std::fmt::Display) -> Error {
    Error::Plugin(err.to_string())
}

impl<R: Runtime> SecureStore<R> {
    /// The value stored under `name`, or `None` when there is none.
    pub fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let response: Value = self
            .0
            .run_mobile_plugin("get", Name { name })
            .map_err(plugin)?;
        let Some(encoded) = response.value.map(Zeroizing::new) else {
            return Ok(None);
        };
        STANDARD
            .decode(encoded.as_bytes())
            .map(|bytes| Some(Zeroizing::new(bytes)))
            .map_err(|err| Error::Malformed(err.to_string()))
    }

    /// Stores `value` under `name`, replacing any previous value. Returns
    /// once the ciphertext is committed to storage.
    pub fn set(&self, name: &str, value: &[u8]) -> Result<()> {
        let encoded = Zeroizing::new(STANDARD.encode(value));
        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "set",
                Entry {
                    name,
                    value: &encoded,
                },
            )
            .map(|_| ())
            .map_err(plugin)
    }

    /// Removes the value stored under `name`; succeeds if there was none.
    pub fn delete(&self, name: &str) -> Result<()> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("delete", Name { name })
            .map(|_| ())
            .map_err(plugin)
    }
}

/// Access to the [`SecureStore`] from an app handle.
pub trait SecureStoreExt<R: Runtime> {
    fn secure_store(&self) -> &SecureStore<R>;
}

impl<R: Runtime, T: Manager<R>> SecureStoreExt<R> for T {
    fn secure_store(&self) -> &SecureStore<R> {
        self.state::<SecureStore<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("secure-store")
        .setup(|app, api| {
            let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "SecureStorePlugin")?;
            app.manage(SecureStore(handle));
            Ok(())
        })
        .build()
}
