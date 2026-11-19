//! The encrypted database file, its key, and the one-time migration of a
//! plaintext database (see docs/storage.md).
//!
//! Files next to the database (`organizer.db`):
//! - `organizer.db.encrypting`: the encrypted copy being written by a
//!   migration. Always derived from a plaintext original that still exists.
//! - `organizer.db.plaintext-backup`: the plaintext original while the
//!   encrypted copy is swapped in; deleted only after the encrypted database
//!   opened with its key.
//!
//! Migration order (each step survives a crash at any point):
//! 1. export the plaintext database into `.encrypting` with a new key and
//!    verify the copy (schema version and row counts of every table);
//! 2. store the key;
//! 3. rename the original to `.plaintext-backup`;
//! 4. rename `.encrypting` to the database name;
//! 5. open the database with the key, then delete the backup.
//!
//! At every point at least one complete copy of the data exists, and an
//! ambiguous state is reported as [`StoreError::FileState`] instead of being
//! repaired by deleting anything.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, params};

use super::{Store, StoreError, StoreResult, apply_key};
use crate::core::keys::{EncryptionKey, KeyStore};

/// Suffix of the plaintext original kept while the encrypted copy is swapped in.
pub const BACKUP_SUFFIX: &str = ".plaintext-backup";
/// Suffix of the encrypted copy being written by a migration.
pub const EXPORT_SUFFIX: &str = ".encrypting";

/// First 16 bytes of every plaintext SQLite database.
const PLAINTEXT_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// Where a protected store lives and where its key is kept.
#[derive(Clone)]
pub(super) struct Protected {
    path: PathBuf,
    keys: Arc<dyn KeyStore>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Missing,
    Empty,
    Plaintext,
    /// Not a plaintext SQLite file: SQLCipher (or something else; the key
    /// check tells them apart).
    Encrypted,
}

struct Paths {
    db: PathBuf,
    export: PathBuf,
    backup: PathBuf,
}

impl Paths {
    fn new(db: &Path) -> Self {
        let with_suffix = |suffix: &str| {
            let mut name = OsString::from(db.as_os_str());
            name.push(suffix);
            PathBuf::from(name)
        };
        Self {
            db: db.to_path_buf(),
            export: with_suffix(EXPORT_SUFFIX),
            backup: with_suffix(BACKUP_SUFFIX),
        }
    }
}

impl Store {
    /// Opens the encrypted database at `path` with the key from `keys`,
    /// creating both on first run, finishing an interrupted migration, and
    /// encrypting a plaintext database left by an older version.
    ///
    /// [`Store::wipe_all`] on the returned store also deletes the file and
    /// the key and continues with a new key and a new file.
    pub fn open_protected(path: impl AsRef<Path>, keys: Arc<dyn KeyStore>) -> StoreResult<Self> {
        let paths = Paths::new(path.as_ref());
        let key = prepare(&paths, keys.as_ref())?;
        let mut store = Store::open(&paths.db, Some(&key))?;
        // The encrypted database opened with its key: the plaintext
        // original is no longer needed.
        remove_if_exists(&paths.backup)?;
        store.protected = Some(Protected {
            path: paths.db,
            keys,
        });
        Ok(store)
    }

    /// Replaces the database file and its key with new ones (sign-out).
    /// Called after the rows were wiped, so a failure here never leaves the
    /// previous account's data readable through this store.
    pub(super) fn reset_protected_files(&mut self) -> StoreResult<()> {
        let Some(protected) = self.protected.clone() else {
            return Ok(());
        };
        // Close the file so it can be deleted (Windows refuses otherwise).
        let old = std::mem::replace(&mut self.conn, Connection::open_in_memory()?);
        if let Err((old, err)) = old.close() {
            self.conn = old;
            return Err(err.into());
        }
        let result = replace_files(&protected);
        let reopened = Store::open_protected(&protected.path, protected.keys.clone());
        match (result, reopened) {
            (Ok(()), Ok(fresh)) => {
                *self = fresh;
                Ok(())
            }
            (Err(err), Ok(fresh)) => {
                *self = fresh;
                Err(err)
            }
            // The store keeps its in-memory placeholder for this run; the
            // next start opens (or creates) the file again.
            (_, Err(err)) => Err(err),
        }
    }
}

/// Deletes the database (first) and then its key, so a crash in between
/// leaves a key without a database (a fresh database is created with it),
/// never an encrypted database without its key.
fn replace_files(protected: &Protected) -> StoreResult<()> {
    let paths = Paths::new(&protected.path);
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut name = OsString::from(paths.db.as_os_str());
        name.push(suffix);
        remove_if_exists(Path::new(&name))?;
    }
    remove_if_exists(&paths.export)?;
    remove_if_exists(&paths.backup)?;
    protected.keys.delete()?;
    Ok(())
}

/// Recovers an interrupted migration, migrates a plaintext database, and
/// returns the key for the database at `paths.db`.
fn prepare(paths: &Paths, keys: &dyn KeyStore) -> StoreResult<EncryptionKey> {
    // An interrupted swap (steps 3-5): the backup holds the original.
    if paths.backup.exists() && !paths.db.exists() {
        if paths.export.exists() && keys.load()?.is_some() {
            // Step 4 did not run: the verified copy and its key exist.
            fs::rename(&paths.export, &paths.db)?;
        } else {
            // Nothing to swap in: roll back to the original.
            fs::rename(&paths.backup, &paths.db)?;
        }
    }
    if paths.backup.exists() && file_kind(&paths.db)? != FileKind::Encrypted {
        return Err(StoreError::FileState(format!(
            "both {} and {} exist",
            paths.db.display(),
            paths.backup.display()
        )));
    }

    // A stale export (steps 1-2): the original is intact, the copy is
    // derived from it and can be written again.
    let mut resuming = false;
    if paths.export.exists() {
        if file_kind(&paths.db)? != FileKind::Plaintext {
            return Err(StoreError::FileState(format!(
                "{} exists without a plaintext database to export from",
                paths.export.display()
            )));
        }
        fs::remove_file(&paths.export)?;
        resuming = true;
    }

    match file_kind(&paths.db)? {
        FileKind::Missing | FileKind::Empty => Ok(keys.load_or_create()?),
        FileKind::Encrypted => keys.load()?.ok_or_else(|| {
            StoreError::FileState("the database is encrypted but its key is missing".into())
        }),
        FileKind::Plaintext => {
            let key = match keys.load()? {
                // Step 2 ran before the crash: keep using that key.
                Some(key) if resuming => key,
                Some(_) => {
                    return Err(StoreError::FileState(
                        "the database is not encrypted but a key already exists".into(),
                    ));
                }
                None => EncryptionKey::generate()?,
            };
            export_encrypted(&paths.db, &paths.export, &key)?;
            if keys.load()?.is_none() {
                keys.save(&key)?;
            }
            fs::rename(&paths.db, &paths.backup)?;
            fs::rename(&paths.export, &paths.db)?;
            Ok(key)
        }
    }
}

fn file_kind(path: &Path) -> io::Result<FileKind> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(FileKind::Missing),
        Err(err) => return Err(err),
    };
    let mut header = Vec::with_capacity(PLAINTEXT_HEADER.len());
    file.by_ref()
        .take(PLAINTEXT_HEADER.len() as u64)
        .read_to_end(&mut header)?;
    Ok(if header.is_empty() {
        FileKind::Empty
    } else if header == PLAINTEXT_HEADER {
        FileKind::Plaintext
    } else {
        FileKind::Encrypted
    })
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Row counts of every user table, by name.
fn table_counts(conn: &Connection) -> StoreResult<Vec<(String, i64)>> {
    let names: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    names
        .into_iter()
        .map(|name| {
            let quoted = name.replace('"', "\"\"");
            let count = conn.query_row(&format!("SELECT COUNT(*) FROM \"{quoted}\""), [], |r| {
                r.get(0)
            })?;
            Ok((name, count))
        })
        .collect()
}

fn user_version(conn: &Connection) -> StoreResult<u32> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

/// Writes an encrypted copy of the plaintext database `src` to `dst` with
/// `key` (`sqlcipher_export`), then verifies it opens with the key and holds
/// the same schema version and row counts. `src` is only read.
fn export_encrypted(src: &Path, dst: &Path, key: &EncryptionKey) -> StoreResult<()> {
    let dst_name = dst
        .to_str()
        .ok_or_else(|| StoreError::FileState(format!("path is not UTF-8: {}", dst.display())))?;
    let (version, counts) = {
        let conn = Connection::open(src)?;
        let version = user_version(&conn)?;
        let counts = table_counts(&conn)?;
        conn.execute(
            "ATTACH DATABASE ?1 AS encrypted KEY ?2",
            params![dst_name, key.raw_key_literal().as_str()],
        )?;
        conn.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
        // sqlcipher_export copies schema and rows, not the user version.
        conn.execute_batch(&format!("PRAGMA encrypted.user_version = {version}"))?;
        conn.execute_batch("DETACH DATABASE encrypted")?;
        conn.close().map_err(|(_, err)| err)?;
        (version, counts)
    };

    let copy = Connection::open(dst)?;
    apply_key(&copy, key)?;
    let copy_version = user_version(&copy)?;
    let copy_counts = table_counts(&copy)?;
    copy.close().map_err(|(_, err)| err)?;
    if copy_version != version || copy_counts != counts {
        let _ = fs::remove_file(dst);
        return Err(StoreError::Migration(format!(
            "schema version {copy_version} vs {version}, tables {copy_counts:?} vs {counts:?}"
        )));
    }
    // Windows flushes only through a handle with write access.
    fs::OpenOptions::new().write(true).open(dst)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::{Category, Item, ItemKind, TimeMode};
    use crate::core::keys::MemoryKeyStore;
    use crate::core::merge::{Conflict, Side};
    use chrono::{TimeZone, Utc};

    struct Rig {
        _dir: tempfile::TempDir,
        paths: Paths,
        keys: Arc<MemoryKeyStore>,
    }

    impl Rig {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths = Paths::new(&dir.path().join("organizer.db"));
            Self {
                _dir: dir,
                paths,
                keys: Arc::new(MemoryKeyStore::new()),
            }
        }

        fn open(&self) -> StoreResult<Store> {
            Store::open_protected(&self.paths.db, self.keys.clone())
        }

        fn key(&self) -> Option<EncryptionKey> {
            self.keys.load().unwrap()
        }

        fn no_leftovers(&self) {
            assert!(!self.paths.export.exists(), "export left behind");
            assert!(!self.paths.backup.exists(), "plaintext backup left behind");
        }
    }

    fn item(title: &str) -> Item {
        Item::new(
            ItemKind::Reminder,
            title,
            Utc.with_ymd_and_hms(2026, 3, 4, 9, 0, 0).unwrap(),
            chrono_tz::Europe::Madrid,
            TimeMode::Floating,
        )
        .unwrap()
    }

    /// A plaintext database (as written by older versions) with rows in
    /// several tables. Returns its items, row counts and node id.
    fn plaintext_db(path: &Path) -> (Vec<Item>, Vec<(String, i64)>, String) {
        let mut store = Store::open(path, None).unwrap();
        let category = store
            .create_category(&Category::new("Health", TimeMode::Floating).unwrap())
            .unwrap();
        let mut first = item("Plaintext dentist");
        first.category_id = Some(category.id);
        let first = store.create_item(&first).unwrap();
        store.create_item(&item("Second")).unwrap();
        store
            .save_conflicts(
                first.id,
                &[Conflict::DeleteVsEdit {
                    deleted_side: Side::Remote,
                    edited_fields: vec![],
                }],
            )
            .unwrap();
        store.set_server_cursor("c-7").unwrap();
        store.set_github_cache("{}").unwrap();
        let counts = table_counts(&store.conn).unwrap();
        (
            store.list_items().unwrap(),
            counts,
            store.node_id().to_owned(),
        )
    }

    fn assert_encrypted_with(rig: &Rig, key: &EncryptionKey) {
        assert_eq!(file_kind(&rig.paths.db).unwrap(), FileKind::Encrypted);
        Store::open(&rig.paths.db, Some(key)).unwrap();
    }

    #[test]
    fn first_run_creates_an_encrypted_database_and_a_key() {
        let rig = Rig::new();
        let id = {
            let mut store = rig.open().unwrap();
            store.create_item(&item("Fresh")).unwrap().id
        };
        let key = rig.key().expect("key stored");
        assert_encrypted_with(&rig, &key);
        let store = rig.open().unwrap();
        assert!(store.get_item(id).unwrap().is_some());
        rig.no_leftovers();
    }

    #[test]
    fn plaintext_database_is_encrypted_without_losing_anything() {
        let rig = Rig::new();
        let (items, counts, node) = plaintext_db(&rig.paths.db);
        assert!(counts.iter().any(|(_, n)| *n > 0));

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        assert_eq!(table_counts(&store.conn).unwrap(), counts);
        assert_eq!(
            store.schema_version().unwrap(),
            super::super::MIGRATIONS.len() as u32
        );
        assert_eq!(store.server_cursor().unwrap().as_deref(), Some("c-7"));
        assert_eq!(store.node_id(), node);
        drop(store);
        rig.no_leftovers();
        let key = rig.key().unwrap();
        assert_encrypted_with(&rig, &key);
        let bytes = fs::read(&rig.paths.db).unwrap();
        assert!(
            !bytes
                .windows(b"Plaintext dentist".len())
                .any(|w| w == b"Plaintext dentist")
        );
    }

    #[test]
    fn plaintext_database_with_an_existing_key_is_an_error_and_untouched() {
        let rig = Rig::new();
        plaintext_db(&rig.paths.db);
        rig.keys.load_or_create().unwrap();
        let before = fs::read(&rig.paths.db).unwrap();

        let err = rig.open().err().unwrap();

        assert!(matches!(err, StoreError::FileState(_)), "got {err:?}");
        assert_eq!(fs::read(&rig.paths.db).unwrap(), before);
        assert!(rig.key().is_some());
    }

    #[test]
    fn encrypted_database_without_its_key_is_an_error_and_untouched() {
        let rig = Rig::new();
        rig.open().unwrap().create_item(&item("a")).unwrap();
        rig.keys.delete().unwrap();
        let before = fs::read(&rig.paths.db).unwrap();

        let err = rig.open().err().unwrap();

        assert!(matches!(err, StoreError::FileState(_)), "got {err:?}");
        assert_eq!(fs::read(&rig.paths.db).unwrap(), before);
        assert!(rig.key().is_none(), "no key may be invented");
    }

    #[test]
    fn wrong_stored_key_is_reported_and_untouched() {
        let rig = Rig::new();
        rig.open().unwrap().create_item(&item("a")).unwrap();
        rig.keys.delete().unwrap();
        rig.keys.load_or_create().unwrap();
        let before = fs::read(&rig.paths.db).unwrap();

        let err = rig.open().err().unwrap();

        assert!(matches!(err, StoreError::WrongKey), "got {err:?}");
        assert_eq!(fs::read(&rig.paths.db).unwrap(), before);
    }

    // ----- interrupted migrations -----

    #[test]
    fn crash_after_export_before_key_was_stored_restarts_the_migration() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        // Step 1 ran with a key that was never stored.
        let lost = EncryptionKey::generate().unwrap();
        export_encrypted(&rig.paths.db, &rig.paths.export, &lost).unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
        assert_ne!(rig.key().unwrap(), lost);
    }

    #[test]
    fn crash_with_a_partial_export_restarts_the_migration() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        fs::write(&rig.paths.export, b"half written").unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
    }

    #[test]
    fn crash_after_key_was_stored_resumes_with_that_key() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        // Steps 1-2 ran.
        let key = rig.keys.load_or_create().unwrap();
        export_encrypted(&rig.paths.db, &rig.paths.export, &key).unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
        assert_eq!(rig.key().unwrap(), key);
        assert_encrypted_with(&rig, &key);
    }

    #[test]
    fn crash_after_original_was_moved_aside_completes_the_swap() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        // Steps 1-3 ran: only the backup and the export exist.
        let key = rig.keys.load_or_create().unwrap();
        export_encrypted(&rig.paths.db, &rig.paths.export, &key).unwrap();
        fs::rename(&rig.paths.db, &rig.paths.backup).unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
        assert_encrypted_with(&rig, &key);
    }

    #[test]
    fn crash_after_swap_before_backup_was_deleted_finishes_cleanly() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        // Steps 1-4 ran.
        let key = rig.keys.load_or_create().unwrap();
        export_encrypted(&rig.paths.db, &rig.paths.export, &key).unwrap();
        fs::rename(&rig.paths.db, &rig.paths.backup).unwrap();
        fs::rename(&rig.paths.export, &rig.paths.db).unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
    }

    #[test]
    fn backup_alone_is_restored_and_migrated() {
        let rig = Rig::new();
        let (items, ..) = plaintext_db(&rig.paths.db);
        fs::rename(&rig.paths.db, &rig.paths.backup).unwrap();

        let store = rig.open().unwrap();

        assert_eq!(store.list_items().unwrap(), items);
        drop(store);
        rig.no_leftovers();
    }

    #[test]
    fn backup_next_to_an_undecryptable_database_is_kept() {
        let rig = Rig::new();
        plaintext_db(&rig.paths.db);
        let key = rig.keys.load_or_create().unwrap();
        export_encrypted(&rig.paths.db, &rig.paths.export, &key).unwrap();
        fs::rename(&rig.paths.db, &rig.paths.backup).unwrap();
        fs::rename(&rig.paths.export, &rig.paths.db).unwrap();
        rig.keys.delete().unwrap();
        rig.keys.load_or_create().unwrap();

        assert!(matches!(rig.open().err().unwrap(), StoreError::WrongKey));
        assert!(
            rig.paths.backup.exists(),
            "the plaintext original must stay"
        );
    }

    // ----- sign-out -----

    #[test]
    fn wipe_all_replaces_the_file_and_the_key() {
        let rig = Rig::new();
        let mut store = rig.open().unwrap();
        store.create_item(&item("Previous account")).unwrap();
        let old_key = rig.key().unwrap();
        let old_node = store.node_id().to_owned();

        store.wipe_all().unwrap();

        let new_key = rig.key().expect("a new key is created");
        assert_ne!(new_key, old_key);
        assert!(store.list_items().unwrap().is_empty());
        assert_ne!(store.node_id(), old_node);
        assert_eq!(store.owner_user_id().unwrap(), None);
        // Still usable, and written to the new file with the new key.
        let id = store.create_item(&item("Next account")).unwrap().id;
        drop(store);
        assert!(matches!(
            Store::open(&rig.paths.db, Some(&old_key)).err().unwrap(),
            StoreError::WrongKey
        ));
        let store = rig.open().unwrap();
        assert_eq!(store.list_items().unwrap().len(), 1);
        assert!(store.get_item(id).unwrap().is_some());
        rig.no_leftovers();
    }
}
