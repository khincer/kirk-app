<#
.SYNOPSIS
  Builds static OpenSSL for Android (arm64-v8a, x86_64) in Docker, for
  SQLCipher on Android. Windows wrapper around scripts/android-openssl.sh.

.DESCRIPTION
  Mounts the repository and the OpenSSL sources of the `openssl-src` crate
  (from the Cargo registry, so the version matches Cargo.lock) into an
  ubuntu:24.04 container and runs scripts/android-openssl.sh there.
  Output: src-tauri/.android-openssl/<abi>/{include,lib} (git-ignored).
  Needs Docker Desktop running (Linux containers). See docs/android.md.

.EXAMPLE
  pwsh scripts/android-openssl.ps1
  powershell -ExecutionPolicy Bypass -File scripts/android-openssl.ps1
#>
[CmdletBinding()]
param(
  # Container image; the script installs its own tools in it.
  [string]$Image = "ubuntu:24.04"
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

# The openssl-src version locked for the Android build.
$lock = Get-Content (Join-Path $repo "src-tauri/Cargo.lock") -Raw
$match = [regex]::Match($lock, 'name = "openssl-src"\r?\nversion = "([^"]+)"')
if (-not $match.Success) {
  throw "openssl-src is not in src-tauri/Cargo.lock; run a desktop cargo build first."
}
$version = $match.Groups[1].Value

$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$registry = Join-Path $cargoHome "registry/src"
$crate = Get-ChildItem $registry -Directory -ErrorAction SilentlyContinue |
  ForEach-Object { Join-Path $_.FullName "openssl-src-$version" } |
  Where-Object { Test-Path (Join-Path $_ "openssl/Configure") } |
  Select-Object -First 1
if (-not $crate) {
  throw "openssl-src $version sources not found under $registry; run 'cargo fetch' in src-tauri first."
}
$openssl = Join-Path $crate "openssl"

if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
  throw "docker is not on PATH; install and start Docker Desktop."
}

Write-Host "OpenSSL sources: $openssl"
Write-Host "Building into:   $(Join-Path $repo 'src-tauri/.android-openssl')"
docker run --rm `
  -v "${repo}:/repo" `
  -v "${openssl}:/openssl-src:ro" `
  $Image bash /repo/scripts/android-openssl.sh
if ($LASTEXITCODE -ne 0) {
  throw "the OpenSSL build failed (docker exit code $LASTEXITCODE)"
}
