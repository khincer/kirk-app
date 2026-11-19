#!/usr/bin/env bash
# Builds static OpenSSL for Android (arm64-v8a, x86_64) inside a Linux
# container, for SQLCipher on Android.
#
# Why: SQLCipher only supports OpenSSL as its crypto provider, and OpenSSL's
# build for Android needs a Unix shell, Unix-path Perl and make. Native
# Windows Perl (Strawberry) refuses Android targets and Git Bash's Perl lacks
# modules OpenSSL's Configure needs, so the Android libraries are built here.
#
# Usage (from the repository root, Docker running):
#   docker run --rm -v "$PWD:/repo" -v "<cargo registry openssl-src dir>:/openssl-src:ro" \
#     ubuntu:24.04 bash /repo/scripts/android-openssl.sh
#   (scripts/android-openssl.ps1 does this on Windows.)
#
# Output: src-tauri/.android-openssl/<abi>/{include,lib} (git-ignored).
# The Android build points libsqlite3-sys at it with
# <TARGET>_OPENSSL_DIR / OPENSSL_DIR (see docs/android.md).
set -euo pipefail

NDK_VERSION="r27b"   # matches NDK 27.1.12297006 used by the Gradle project
API_LEVEL=24         # minSdk in src-tauri/gen/android/app/build.gradle.kts
OUT=/repo/src-tauri/.android-openssl

apt-get update -qq
apt-get install -y -qq --no-install-recommends ca-certificates curl unzip make perl >/dev/null

cd /tmp
if [ ! -d "android-ndk-$NDK_VERSION" ]; then
  curl -fsSLo ndk.zip "https://dl.google.com/android/repository/android-ndk-$NDK_VERSION-linux.zip"
  unzip -q ndk.zip
fi
export ANDROID_NDK_ROOT="/tmp/android-ndk-$NDK_VERSION"
export PATH="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"

for pair in "arm64-v8a:android-arm64" "x86_64:android-x86_64"; do
  abi="${pair%%:*}"
  target="${pair##*:}"
  rm -rf "/tmp/openssl-$abi"
  cp -r /openssl-src "/tmp/openssl-$abi"
  cd "/tmp/openssl-$abi"
  ./Configure "$target" -D__ANDROID_API__=$API_LEVEL \
    no-shared no-module no-tests no-comp no-zlib no-ssl3 no-md2 no-rc5 \
    no-weak-ssl-ciphers no-camellia no-idea no-seed no-stdio \
    --prefix="$OUT/$abi" --libdir=lib >/dev/null
  make -j"$(nproc)" build_libs >/dev/null
  make install_dev >/dev/null
  echo "built $abi"
  cd /tmp
done
