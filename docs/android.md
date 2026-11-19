# Android

daymark builds for Android from the same Tauri project (`src-tauri/gen/android`,
minSdk 24, targetSdk 37). This page covers building, running, and what
behaves differently from Windows.

## Prerequisites

| What | Version / where |
| --- | --- |
| Android Studio | its bundled JDK (`C:\Program Files\Android\Android Studio\jbr`) |
| Android SDK | `ANDROID_HOME` set (default `%LOCALAPPDATA%\Android\Sdk`); Gradle installs SDK platform 37 on first build |
| NDK | `27.1.12297006` (SDK Manager, "NDK (Side by side)") |
| Rust targets | `rustup target add aarch64-linux-android x86_64-linux-android` |
| Docker Desktop | Linux containers; only for the one-time OpenSSL step |
| Windows Developer Mode | on (Settings > System > For developers), see [Symlinks](#symlinks-on-windows) |
| Disk | about 3 GB per Android target in `src-tauri/target` plus ~2 GB Gradle intermediates |

Use **PowerShell**, not Git Bash, for every command below.

## One-time: OpenSSL for SQLCipher

SQLCipher needs OpenSSL, and OpenSSL's Android build cannot run on a Windows
host (native Perl refuses Android targets, MSYS Perl lacks modules). So a
static OpenSSL is built once in a Linux container:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/android-openssl.ps1
```

The script finds the `openssl-src` sources locked in `src-tauri/Cargo.lock`
in your Cargo registry (run a desktop `cargo build` or `cargo fetch` first),
mounts them read-only together with the repository into `ubuntu:24.04`, and
runs `scripts/android-openssl.sh` there (it downloads NDK r27b inside the
container). The result lands in `src-tauri/.android-openssl/{arm64-v8a,x86_64}`
(git-ignored). `src-tauri/.cargo/config.toml` points
`AARCH64_LINUX_ANDROID_OPENSSL_DIR` and `X86_64_LINUX_ANDROID_OPENSSL_DIR` at
it; desktop builds never read these.

Rebuild it when `openssl-src` changes in `Cargo.lock`.

## Build

```powershell
$env:NDK_HOME = "$env:ANDROID_HOME\ndk\27.1.12297006"
$env:JAVA_HOME = "C:\Program Files\Android\Android Studio\jbr"
pnpm tauri android build --debug --target aarch64 --apk   # phones
pnpm tauri android build --debug --target x86_64 --apk    # emulator
```

**Project settings are baked in at build time.** The phone cannot read the
repository `.env` at run time, so `src-tauri/build.rs` copies the public
values (`KIRK_SUPABASE_URL`, `KIRK_SUPABASE_PUBLISHABLE_KEY`,
`KIRK_GITHUB_CLIENT_ID`) from `.env` into the build when they are not set in
the environment. Nothing else from `.env` (for example a secret key) is read.
Change `.env`, then rebuild; restarting the app is not enough.

**TLS needs a start-up hook.** HTTPS certificates are checked by Android's
TrustManager through `rustls-platform-verifier`. `src/tls.rs` gives it the
JavaVM and Context at start-up (without that, the first request panics with
"Expect rustls-platform-verifier to be initialized"), and Gradle pulls its
Kotlin half, `org.rustls:rustls-platform-verifier`, from the rustls Maven
repository at the version in `Cargo.lock`.

APKs: `src-tauri/gen/android/app/build/outputs/apk/<abi>/debug/app-<abi>-debug.apk`.
A debug APK is about 210 MB (the native library keeps its debug symbols); a
release build (`--release` instead of `--debug`) is much smaller but needs a
signing key.

Fast Rust-only iteration: `cargo build --package kirk-app --target
aarch64-linux-android --lib`, with the environment `tauri android build`
prints.

### Symlinks on Windows

`tauri android build` links the built `libkirk_app_lib.so` into
`gen/android/app/src/main/jniLibs/<abi>/` with a symbolic link. Windows only
allows that with Developer Mode on (or the "Create symbolic links" right).
Without it the build compiles the Rust library, then stops with "Creation
symbolic link is not allowed for this system". Workaround without Developer
Mode, after that failed run:

```powershell
Copy-Item src-tauri\target\aarch64-linux-android\debug\libkirk_app_lib.so `
  src-tauri\gen\android\app\src\main\jniLibs\arm64-v8a\ -Force
cd src-tauri\gen\android
.\gradlew.bat assembleArm64Debug -x rustBuildArm64Debug `
  -PabiList=arm64-v8a -ParchList=arm64 -PtargetList=aarch64
# x86_64: jniLibs\x86_64, assembleX86_64Debug -x rustBuildX86_64Debug,
#         -PabiList=x86_64 -ParchList=x86_64 -PtargetList=x86_64
```

The copied `.so` files are git-ignored (`gen/android/app/.gitignore`).

## Release signing

Release APKs are signed when `src-tauri/gen/android/keystore.properties`
exists (git-ignored):

```properties
storeFile=C:/Users/<you>/.android-keys/daymark-release.jks
storePassword=...
keyAlias=daymark
keyPassword=...
```

Without it, release builds are unsigned and Android refuses to install them.
Keep the keystore and its password backed up outside the repository: every
future update must be signed with the same key, or Android rejects it and the
app has to be uninstalled (losing its local data). A debug build is signed
with a different key, so switching between debug and release on a device also
needs an uninstall.

Release build (Developer Mode off, same workaround as above):

```powershell
pnpm tauri android build --target aarch64 --apk
Copy-Item src-tauri\target\aarch64-linux-android\release\libkirk_app_lib.so `
  src-tauri\gen\android\app\src\main\jniLibs\arm64-v8a\ -Force
cd src-tauri\gen\android
.\gradlew.bat assembleArm64Release -x rustBuildArm64Release `
  -PabiList=arm64-v8a -ParchList=arm64 -PtargetList=aarch64
```

Output: `app/build/outputs/apk/arm64/release/app-arm64-release.apk`.

## Run

- **Emulator:** create an x86_64 image in Android Studio's Device Manager
  (API 33+ to see the notification permission prompt), start it, then
  `pnpm tauri android dev`, or install the x86_64 APK with `adb install -r <apk>`.
- **Device:** enable USB debugging, connect, check `adb devices`, then
  `pnpm tauri android dev`, or `adb install -r` the arm64 APK.
- Logs: `adb logcat | Select-String "kirk|Tauri|Notification|SecureStore"`.

## Edge to edge

targetSdk 35+ makes the app draw edge to edge: the WebView would otherwise run
under the status bar and the gesture bar. `MainActivity` keeps the system bars
transparent (`enableEdgeToEdge()`) and pads the content view with the
system-bar and display-cutout insets, so the header starts below the status
bar and the bottom bar ends above the navigation bar. While the keyboard is
open the bottom padding grows to the keyboard height, so the focused field in
the reminder editor stays visible.

The strip behind each system bar shows the window background, set per theme
in `res/values/themes.xml` (paper `#F4F1EA`) and `res/values-night/themes.xml`
(ink `#0B0B0C`), the same colours as `--page` in `src/shared/styles/tokens.css`.
`enableEdgeToEdge()` picks light or dark status-bar icons from the system
theme. Change both places together.

## App icon

`src-tauri/icons/source/` holds the SVG master and the Android adaptive layers
(background, foreground inside the 66% safe zone, monochrome for themed
icons). Regenerate every Windows and Android size with:

```powershell
pnpm tauri icon src-tauri/icons/source/icon-manifest.json
```

It rewrites `src-tauri/icons/*` and `gen/android/app/src/main/res/mipmap-*`;
delete the `src-tauri/icons/ios` folder it also creates (no iOS target).

## What differs from Windows

- **No tray, no start at login.** The UI reads `get_capabilities` and hides
  both on Android.
- **Reminders are OS alarms** registered by the app: the next 14 days, at
  most 50 occurrences, re-registered at start, after every edit and sync
  round, after a zone change, and hourly while open. Details:
  `docs/notifications.md#android`.
- **Secrets in the Android Keystore:** the database key, the Supabase
  session and the GitHub token are entries of the local
  `tauri-plugin-secure-store` (`src-tauri/plugins/secure-store`). Each value
  is sealed with AES-256-GCM under a non-exportable Keystore key, with the
  entry name as authenticated data; only the ciphertext is stored, in
  app-private `SharedPreferences`. A failure is an error, never a plaintext
  fallback. The unprotected `organizer.key` of the interim build is migrated
  into the Keystore and deleted on first start. Details: `docs/storage.md`.
- **No backup:** `allowBackup="false"` and `data_extraction_rules.xml`
  exclude the app from cloud backup and device transfer, because Keystore
  keys stay on the device and restored ciphertext could not be decrypted.
  A new device signs in and syncs instead.

## Limitations

- **Doze and battery optimizations** can delay alarms. Alarms use
  `allowWhileIdle`, but Android rate-limits idle alarms (roughly one per app
  every 9 minutes) and some vendors delay them further.
- **Exact alarms:** Android 12-12L uses `SCHEDULE_EXACT_ALARM` (granted at
  install; the user can revoke it under "Alarms & reminders"). Android 13+
  uses `USE_EXACT_ALARM`, which Google Play only allows for alarm, calendar
  and reminder apps. Without either, the notification plugin falls back to
  inexact alarms, which can be minutes late.
- **Reboot:** the notification plugin's `BOOT_COMPLETED` receiver re-arms
  the registered alarms and shows those that came due while the device was
  off, about 15 s after boot. No app code runs then, so nothing beyond the
  registered window is added until daymark is opened.
- **Window:** reminders more than 14 days ahead (or beyond the first 50) are
  registered only when daymark runs again.
- **Zone changes while closed:** floating reminders keep their old instant
  until daymark runs again (it re-registers at start).
- **Notifications blocked:** Settings shows "Notifications are blocked";
  alarms stay registered and show once notifications are allowed.

## Checking by hand

No instrumented tests run yet. After installing a debug APK:

1. **Secure store:** sign in, force-stop the app (`adb shell am force-stop
   com.kirk.organizer`), reopen: still signed in, data still there.
   `adb shell run-as com.kirk.organizer ls files shared_prefs` shows no
   `organizer.key`, and `shared_prefs/com.kirk.organizer.secure-store.xml`
   holds only Base64 ciphertext.
2. **Migration:** install an interim build, add data, install this build over
   it: the data opens and `organizer.key` is gone.
3. **Reminders:** create a reminder 2 minutes ahead and swipe the app away:
   it fires. Mark an occurrence of a daily reminder done: its alarm is
   cancelled (`adb shell dumpsys alarm | Select-String kirk`).
4. **Reboot:** create a reminder 5 minutes ahead, `adb reboot`, unlock: it
   fires (late ones show about 15 s after boot).
5. **Permission:** on Android 13+, deny the notification prompt: Settings
   shows "Notifications are blocked".
6. **UI:** Settings has no "Start at login" switch and no tray hint.
7. **Insets:** in light and dark, portrait and landscape, with gesture and
   3-button navigation, the top bar starts below the status bar and the bottom
   bar sits above the navigation bar. Open the reminder editor and focus the
   last field: it stays above the keyboard.
8. **Icon:** the launcher shows the sun and stroke; with themed icons on
   (Android 13+), the monochrome version.

## CI

CI builds and tests desktop only. An Android CI job (OpenSSL step or a
cached artifact, NDK, `tauri android build`) is a later step.
