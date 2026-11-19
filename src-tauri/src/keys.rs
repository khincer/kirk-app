//! Where the database key is kept between runs (adapters for
//! [`crate::core::keys::KeyStore`]).
//!
//! - Windows: one file next to the database (`organizer.key`), protected
//!   with DPAPI (`CryptProtectData`, current user scope). Only the same
//!   Windows account on the same machine can unprotect it; copying the file
//!   elsewhere does not reveal the key.
//! - Android: [`VaultKeyStore`], an entry in the secure-store plugin, sealed
//!   with a non-exportable Android Keystore key. Earlier Android builds kept
//!   the key unprotected in `organizer.key`; that file is migrated into the
//!   vault and deleted on first start.
//! - Other platforms (CI only): the file, unprotected.
//!
//! File format: `KKEY`, a format version byte, a scheme byte (see
//! [`Scheme`]), then the (protected) key bytes.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::core::keys::{EncryptionKey, KeyError, KeyStore};
use crate::vault::{Vault, VaultError};

/// File name of the key next to the database.
pub const KEY_FILE: &str = "organizer.key";

const MAGIC: &[u8; 4] = b"KKEY";
const FORMAT_VERSION: u8 = 1;

/// How the key bytes in the file are protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// Stored as is (non-Windows desktop; the interim Android file).
    Unprotected,
    /// Windows DPAPI, current user.
    #[cfg(windows)]
    Dpapi,
}

impl Scheme {
    fn tag(self) -> u8 {
        match self {
            Self::Unprotected => 0,
            #[cfg(windows)]
            Self::Dpapi => 1,
        }
    }

    fn protect(self, key: &EncryptionKey) -> Result<Vec<u8>, KeyError> {
        match self {
            Self::Unprotected => Ok(key.as_bytes().to_vec()),
            #[cfg(windows)]
            Self::Dpapi => dpapi::protect(key.as_bytes()),
        }
    }

    fn unprotect(self, payload: &[u8]) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        match self {
            Self::Unprotected => Ok(Zeroizing::new(payload.to_vec())),
            #[cfg(windows)]
            Self::Dpapi => dpapi::unprotect(payload),
        }
    }
}

/// The key in one file, protected by `scheme`.
#[derive(Debug, Clone)]
pub struct FileKeyStore {
    path: PathBuf,
    scheme: Scheme,
}

impl FileKeyStore {
    pub fn new(path: impl Into<PathBuf>, scheme: Scheme) -> Self {
        Self {
            path: path.into(),
            scheme,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn temp_path(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".tmp");
        PathBuf::from(name)
    }
}

fn unavailable(err: io::Error) -> KeyError {
    KeyError::Unavailable(err.to_string())
}

impl KeyStore for FileKeyStore {
    fn load(&self) -> Result<Option<EncryptionKey>, KeyError> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(unavailable(err)),
        };
        let Some((header, payload)) = bytes.split_at_checked(6) else {
            return Err(KeyError::Corrupt("the key file is truncated".into()));
        };
        if &header[..4] != MAGIC || header[4] != FORMAT_VERSION {
            return Err(KeyError::Corrupt(
                "the key file has an unknown format".into(),
            ));
        }
        if header[5] != self.scheme.tag() {
            return Err(KeyError::Corrupt(format!(
                "the key file uses protection scheme {}, expected {}",
                header[5],
                self.scheme.tag()
            )));
        }
        let raw = self.scheme.unprotect(payload)?;
        EncryptionKey::from_slice(&raw)
            .map(Some)
            .ok_or_else(|| KeyError::Corrupt("the stored key has the wrong length".into()))
    }

    /// Writes a temporary file, flushes it to disk, then renames it over the
    /// key file, so a crash leaves either the old or the new key.
    fn save(&self, key: &EncryptionKey) -> Result<(), KeyError> {
        let payload = self.scheme.protect(key)?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(6 + payload.len()));
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&[FORMAT_VERSION, self.scheme.tag()]);
        bytes.extend_from_slice(&payload);
        let temp = self.temp_path();
        let write = || -> io::Result<()> {
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &self.path)
        };
        write().map_err(|err| {
            let _ = fs::remove_file(&temp);
            unavailable(err)
        })
    }

    fn delete(&self) -> Result<(), KeyError> {
        for path in [self.temp_path(), self.path.clone()] {
            match fs::remove_file(&path) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(unavailable(err)),
                _ => {}
            }
        }
        Ok(())
    }
}

/// The key in a [`Vault`] entry (Android: sealed by the Android Keystore).
///
/// `legacy` is the interim unprotected key file of earlier Android builds.
/// When the vault has no key but that file does, the key is re-wrapped into
/// the vault, read back, and only then is the file deleted. A vault failure
/// is always an error: the key is never read from or written to a plaintext
/// file instead.
pub struct VaultKeyStore {
    vault: Arc<dyn Vault>,
    name: &'static str,
    legacy: Option<FileKeyStore>,
}

impl VaultKeyStore {
    pub fn new(vault: Arc<dyn Vault>, name: &'static str, legacy: Option<FileKeyStore>) -> Self {
        Self {
            vault,
            name,
            legacy,
        }
    }

    fn read(&self) -> Result<Option<EncryptionKey>, KeyError> {
        match self.vault.get(self.name).map_err(vault_unavailable)? {
            Some(raw) => EncryptionKey::from_slice(&raw)
                .map(Some)
                .ok_or_else(|| KeyError::Corrupt("the stored key has the wrong length".into())),
            None => Ok(None),
        }
    }
}

fn vault_unavailable(err: VaultError) -> KeyError {
    KeyError::Unavailable(err.0)
}

impl KeyStore for VaultKeyStore {
    fn load(&self) -> Result<Option<EncryptionKey>, KeyError> {
        if let Some(key) = self.read()? {
            return Ok(Some(key));
        }
        let Some(legacy) = &self.legacy else {
            return Ok(None);
        };
        let Some(key) = legacy.load()? else {
            return Ok(None);
        };
        self.save(&key)?;
        if self.read()?.as_ref() != Some(&key) {
            return Err(KeyError::Unavailable(
                "the migrated key did not read back from secure storage".into(),
            ));
        }
        legacy.delete()?;
        Ok(Some(key))
    }

    fn save(&self, key: &EncryptionKey) -> Result<(), KeyError> {
        self.vault
            .set(self.name, key.as_bytes())
            .map_err(vault_unavailable)
    }

    fn delete(&self) -> Result<(), KeyError> {
        self.vault.delete(self.name).map_err(vault_unavailable)?;
        if let Some(legacy) = &self.legacy {
            legacy.delete()?;
        }
        Ok(())
    }
}

/// The key store for desktop platforms, keeping the key in `dir` (the app
/// data directory, next to the database). Android uses [`VaultKeyStore`]
/// (see `crate::platform`).
#[cfg(not(target_os = "android"))]
pub fn platform_key_store(dir: &Path) -> Arc<dyn KeyStore> {
    let path = dir.join(KEY_FILE);
    #[cfg(windows)]
    {
        Arc::new(FileKeyStore::new(path, Scheme::Dpapi))
    }
    #[cfg(not(windows))]
    {
        // Linux/macOS builds are not shipped (CI only); no OS protection.
        Arc::new(FileKeyStore::new(path, Scheme::Unprotected))
    }
}

#[cfg(windows)]
mod dpapi {
    //! `CryptProtectData` / `CryptUnprotectData` with the current user's
    //! credentials and no UI.

    use std::ptr;

    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroizing;

    use crate::core::keys::KeyError;

    /// Extra entropy so another program running as the same user cannot
    /// unprotect the blob with a plain `CryptUnprotectData` call.
    const ENTROPY: &[u8] = b"com.kirk.organizer/database-key/v1";

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(data.len()).unwrap_or(u32::MAX),
            pbData: data.as_ptr().cast_mut(),
        }
    }

    fn failed(call: &str) -> KeyError {
        // SAFETY: reads the calling thread's last error code.
        let code = unsafe { GetLastError() };
        KeyError::Unavailable(format!("{call} failed (Windows error {code})"))
    }

    /// Copies the DPAPI-allocated output and frees it (zeroed first).
    fn take(output: CRYPT_INTEGER_BLOB) -> Zeroizing<Vec<u8>> {
        // SAFETY: on success DPAPI returns `cbData` readable bytes at
        // `pbData`, allocated with LocalAlloc and owned by the caller.
        unsafe {
            let bytes = Zeroizing::new(
                std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec(),
            );
            ptr::write_bytes(output.pbData, 0, output.cbData as usize);
            LocalFree(output.pbData.cast());
            bytes
        }
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>, KeyError> {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: all pointers are valid for the call; DPAPI only reads the
        // input and entropy blobs.
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(failed("CryptProtectData"));
        }
        Ok(take(output).to_vec())
    }

    pub fn unprotect(data: &[u8]) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        let input = blob(data);
        let entropy = blob(ENTROPY);
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: as in `protect`.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(failed("CryptUnprotectData"));
        }
        Ok(take(output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn round_trip(scheme: Scheme) -> (tempfile::TempDir, FileKeyStore, EncryptionKey) {
        let dir = tempfile::tempdir().unwrap();
        let store = FileKeyStore::new(dir.path().join(KEY_FILE), scheme);
        assert!(store.load().unwrap().is_none());
        let key = store.load_or_create().unwrap();
        assert_eq!(store.load().unwrap(), Some(key.clone()));
        // A second store on the same file (next launch) reads the same key.
        let again = FileKeyStore::new(store.path(), scheme);
        assert_eq!(again.load_or_create().unwrap(), key);
        (dir, store, key)
    }

    #[test]
    fn unprotected_file_round_trips_and_deletes() {
        let (_dir, store, _) = round_trip(Scheme::Unprotected);
        store.delete().unwrap();
        store.delete().unwrap();
        assert!(store.load().unwrap().is_none());
        assert!(!store.path().exists());
    }

    use crate::vault::{MemoryVault, Vault, names};

    fn vault_store(vault: &Arc<MemoryVault>, legacy: Option<FileKeyStore>) -> VaultKeyStore {
        VaultKeyStore::new(vault.clone(), names::DATABASE_KEY, legacy)
    }

    #[test]
    fn vault_store_round_trips_and_deletes() {
        let vault = Arc::new(MemoryVault::new());
        let store = vault_store(&vault, None);
        assert!(store.load().unwrap().is_none());
        let key = store.load_or_create().unwrap();
        assert_eq!(
            vault.raw(names::DATABASE_KEY).unwrap(),
            key.as_bytes().to_vec()
        );
        assert_eq!(vault_store(&vault, None).load().unwrap(), Some(key));
        store.delete().unwrap();
        store.delete().unwrap();
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn vault_store_migrates_the_interim_unprotected_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = FileKeyStore::new(dir.path().join(KEY_FILE), Scheme::Unprotected);
        let key = file.load_or_create().unwrap();
        let vault = Arc::new(MemoryVault::new());

        let store = vault_store(&vault, Some(file.clone()));
        assert_eq!(store.load().unwrap(), Some(key.clone()));
        // Re-wrapped in the vault, then the plaintext file is gone.
        assert_eq!(
            vault.raw(names::DATABASE_KEY).unwrap(),
            key.as_bytes().to_vec()
        );
        assert!(!file.path().exists());
        assert_eq!(store.load().unwrap(), Some(key));
    }

    #[test]
    fn a_failed_migration_keeps_the_key_file_and_reports_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = FileKeyStore::new(dir.path().join(KEY_FILE), Scheme::Unprotected);
        let key = file.load_or_create().unwrap();
        let vault = Arc::new(MemoryVault::new());
        vault.fail_with(Some("keystore unavailable"));

        let store = vault_store(&vault, Some(file.clone()));
        assert!(matches!(store.load(), Err(KeyError::Unavailable(_))));
        assert_eq!(file.load().unwrap(), Some(key.clone()));

        // Next start, with a working keystore, migrates.
        vault.fail_with(None);
        assert_eq!(store.load().unwrap(), Some(key));
        assert!(!file.path().exists());
    }

    #[test]
    fn vault_failures_are_errors_never_a_plaintext_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(MemoryVault::new());
        vault.fail_with(Some("keystore unavailable"));
        let file = FileKeyStore::new(dir.path().join(KEY_FILE), Scheme::Unprotected);
        let store = vault_store(&vault, Some(file.clone()));
        assert!(matches!(store.load(), Err(KeyError::Unavailable(_))));
        assert!(matches!(
            store.load_or_create(),
            Err(KeyError::Unavailable(_))
        ));
        assert!(matches!(
            store.save(&EncryptionKey::generate().unwrap()),
            Err(KeyError::Unavailable(_))
        ));
        assert!(!file.path().exists(), "nothing written outside the vault");
    }

    #[test]
    fn a_vault_key_of_the_wrong_length_is_corrupt() {
        let vault = Arc::new(MemoryVault::new());
        vault.set(names::DATABASE_KEY, &[1; 16]).unwrap();
        assert!(matches!(
            vault_store(&vault, None).load(),
            Err(KeyError::Corrupt(_))
        ));
    }

    #[test]
    fn delete_also_removes_a_leftover_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = FileKeyStore::new(dir.path().join(KEY_FILE), Scheme::Unprotected);
        let vault = Arc::new(MemoryVault::new());
        let store = vault_store(&vault, Some(file.clone()));
        store.load_or_create().unwrap();
        file.save(&EncryptionKey::generate().unwrap()).unwrap();
        store.delete().unwrap();
        assert!(!file.path().exists());
        assert!(vault.raw(names::DATABASE_KEY).is_none());
    }

    #[test]
    fn corrupt_files_are_reported_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileKeyStore::new(dir.path().join(KEY_FILE), Scheme::Unprotected);
        fs::write(store.path(), b"garbage").unwrap();
        assert!(matches!(store.load(), Err(KeyError::Corrupt(_))));
        assert!(matches!(store.load_or_create(), Err(KeyError::Corrupt(_))));
        assert_eq!(fs::read(store.path()).unwrap(), b"garbage");
    }

    /// Uses the real DPAPI with the current Windows user.
    #[cfg(windows)]
    #[test]
    fn dpapi_file_round_trips_and_never_holds_the_raw_key() {
        let (_dir, store, key) = round_trip(Scheme::Dpapi);
        let file = fs::read(store.path()).unwrap();
        assert!(!contains(&file, key.as_bytes()), "raw key found in file");
        // An unprotected reader refuses the DPAPI file instead of misreading it.
        let plain = FileKeyStore::new(store.path(), Scheme::Unprotected);
        assert!(matches!(plain.load(), Err(KeyError::Corrupt(_))));
        store.delete().unwrap();
        assert!(store.load().unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trips_bytes_and_rejects_tampering() {
        let secret = [42u8; 32];
        let mut protected = dpapi::protect(&secret).unwrap();
        assert!(!contains(&protected, &secret));
        assert_eq!(dpapi::unprotect(&protected).unwrap().as_slice(), secret);
        let last = protected.len() - 1;
        protected[last] ^= 0xff;
        assert!(dpapi::unprotect(&protected).is_err());
    }
}
