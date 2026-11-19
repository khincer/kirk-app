# Local storage and encryption

The local database is SQLite encrypted with SQLCipher (`rusqlite` with
`bundled-sqlcipher-vendored-openssl` on desktop, `bundled-sqlcipher` plus a
prebuilt static OpenSSL on Android). Its key is 32 random bytes from the
OS CSPRNG, applied as a raw key (`PRAGMA key = "x'<64 hex>'"`, no
passphrase derivation) as the first statement on every connection.

Code: `src-tauri/src/core/store/protected.rs` (open, migration, recovery,
sign-out reset), `src-tauri/src/core/keys.rs` (`EncryptionKey`, the
`KeyStore` port), `src-tauri/src/keys.rs` (platform adapters),
`src-tauri/src/vault.rs` (the secure-storage port used on Android).

## Files

All in the app data directory (Windows: `%APPDATA%\com.kirk.organizer`):

| File | What it is |
| --- | --- |
| `organizer.db` | The encrypted database. |
| `organizer.key` | Windows: the database key, protected as described below. Android: none (the key is in the Keystore vault). |
| `organizer.db.encrypting` | Only during a migration: the encrypted copy being written. |
| `organizer.db.plaintext-backup` | Only during a migration: the plaintext original, until the encrypted copy opened. |
| `organizer.key.tmp` | Only while the key is written (write, flush, rename). |

## Key protection

- **Windows:** the key is protected with DPAPI (`CryptProtectData`, current
  user, with app-specific entropy). Only the same Windows account on the same
  machine can unprotect it, so a copied `organizer.db` + `organizer.key` pair
  is useless elsewhere.
- **Android:** the key is the `database-key` entry of the local
  secure-store plugin (`src-tauri/plugins/secure-store`, adapter
  `VaultKeyStore`). The plugin seals each value with AES-256-GCM under a key
  generated inside the Android Keystore (non-exportable, hardware-backed
  where the device has it), binds the entry name as authenticated data, and
  keeps only the ciphertext in app-private `SharedPreferences`. There is no
  `organizer.key` file. If the Keystore call fails, the start stops with
  `StoreError::Key`; the key is never read from or written to a plaintext
  file instead. The Supabase session and the GitHub token are separate
  entries of the same store (`supabase-session`, `github-token`).
- **Migration from the interim Android build:** earlier Android builds kept
  the key unprotected in `organizer.key`. On the first start with the
  Keystore, `VaultKeyStore` reads that file, stores the key in the vault,
  reads it back, and only then deletes the file. If the vault write fails,
  the file is kept and the start stops; the next start tries again.
- **Backups:** Keystore keys never leave the device, so Android backup and
  device-to-device transfer are disabled in the app manifest
  (`allowBackup="false"`, `data_extraction_rules.xml`). A restored
  ciphertext could not be decrypted.
- **Other desktop platforms (CI only):** the key file, unprotected.

`EncryptionKey` never prints its bytes (`Debug` is redacted) and zeroes them
on drop.

## Opening (`Store::open_protected`)

1. Recover an interrupted migration (see below).
2. If there is no database, create one with the stored key, or a new key.
3. If the database is plaintext (header `SQLite format 3\0`) and no key
   exists, migrate it.
4. Open with the key and read `sqlite_master` to check it. A key that does
   not decrypt the file yields `StoreError::WrongKey`; the file is only read.

The app stops at start-up (the error is logged) instead of creating an
empty database when anything does not fit:

- encrypted database but no key → `FileState`;
- plaintext database but a key already exists (and no migration was
  running) → `FileState`;
- the key does not decrypt the database → `WrongKey`;
- the key file is unreadable (DPAPI refused, unknown format) → `Key`.

Nothing is deleted in these cases.

## Migration of a plaintext database

Older versions stored `organizer.db` in plaintext. On the first start with
encryption:

1. Export with `ATTACH DATABASE '<db>.encrypting' AS encrypted KEY "x'…'"`,
   `SELECT sqlcipher_export('encrypted')`, copy `PRAGMA user_version`, then
   verify that the copy opens with the key and that the schema version and
   the row count of every table match.
2. Store the key.
3. Rename `organizer.db` to `organizer.db.plaintext-backup`.
4. Rename `organizer.db.encrypting` to `organizer.db`.
5. Open the database with the key, then delete the backup.

A crash at any point leaves at least one complete copy, and the next start
continues:

| Found on start | Action |
| --- | --- |
| plaintext db + `.encrypting`, no key | Delete the copy (derived), migrate again. |
| plaintext db + `.encrypting` + key | Delete the copy, migrate again with that key. |
| backup + `.encrypting` + key, no db | Finish step 4, then 5. |
| backup + encrypted db | Open with the key; delete the backup only if that works. |
| backup only | Rename it back and migrate. |

## Sign-out

`Store::wipe_all` deletes every row and `VACUUM`s (as before). On a store
opened with `open_protected` it then closes the connection, deletes the
database file (and any `-journal`/`-wal`/`-shm`), then the key, and opens a
new database with a new key **in place**: the sync worker, the reminder
scheduler and the GitHub service share one `Arc<Mutex<Store>>`, so the
store behind that mutex is replaced rather than deleting a file another
connection still has open.

The database is deleted before the key, so a crash in between leaves a key
without a database (a new database is created with it), never an
encrypted database without its key. If deleting the file fails, the rows
are already gone and the store reopens the existing file.

The same reset runs when a different account signs in on a device that
still holds another account's data.

## Building

SQLCipher builds a vendored OpenSSL, which needs Perl and a make tool
(`make` on Linux, MSVC's `nmake` on Windows):

- **Windows:** a native Perl (Strawberry Perl, `C:\Strawberry\perl\bin`).
  The MSYS Perl from Git Bash (`/usr/bin/perl`) breaks OpenSSL's
  `Configure`, so build from PowerShell with Strawberry Perl first on
  `PATH`, or set `OPENSSL_SRC_PERL` to Strawberry's `perl.exe` for the shell
  session. NASM on `PATH` enables OpenSSL's assembly; without it the build
  falls back to slower C code (`no-asm`). Keep the target directory path
  short: very long paths break OpenSSL's `Configure` ("... is given as
  source ..., but is missing"); the default `src-tauri/target` is fine.
- **Linux (CI):** `perl` and `make` are preinstalled on the runners.
- **Android:** OpenSSL's Android build cannot run on a Windows host, so a
  static OpenSSL is prebuilt in Docker (`scripts/android-openssl.ps1`) and
  linked through `bundled-sqlcipher`; see `docs/android.md`.

The first build compiles OpenSSL and takes several minutes; it is cached
afterwards.

## Tests

`cargo test` covers: no plaintext in an encrypted file, wrong key →
`WrongKey` with the file unchanged, plaintext → encrypted migration
(tables, rows, schema version, no plaintext left), every interrupted
migration state, the sign-out reset (new key, new file, old key no longer
opens it), the `KeyStore` fake, on Windows a real DPAPI round trip, and the
Android adapters (`VaultKeyStore`, `VaultSecretStore`, `VaultTokenStore`)
against the in-memory `MemoryVault`: round trip, the interim key file
migration (and a failed one keeping the file), and vault failures as errors
with nothing written outside the vault. The Kotlin side is checked by hand
(`docs/android.md`).
Tests use temporary directories, never the real app data directory.
