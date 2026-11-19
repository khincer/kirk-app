//! Build script: Tauri codegen, plus baking the public project settings in.
//!
//! The app reads its Supabase URL, publishable key and GitHub App client id
//! with `option_env!` (see `sync/config.rs`, `github/config.rs`). Builds that
//! run somewhere else than the build machine (Android, installed releases)
//! cannot read the repository `.env` at run time, so when one of these
//! variables is not set in the build environment it is taken from `../.env`.
//!
//! Only the allowlisted public values are read. Anything else in `.env`, such
//! as a Supabase secret key, never reaches the binary.

use std::path::Path;

const BAKED: [&str; 4] = [
    "KIRK_SUPABASE_URL",
    "KIRK_SUPABASE_PUBLISHABLE_KEY",
    "KIRK_SUPABASE_ANON_KEY",
    "KIRK_GITHUB_CLIENT_ID",
];

fn main() {
    bake_public_settings();
    tauri_build::build()
}

fn bake_public_settings() {
    let dotenv = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
    println!("cargo:rerun-if-changed={}", dotenv.display());
    for name in BAKED {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let Ok(text) = std::fs::read_to_string(&dotenv) else {
        return;
    };
    for (name, value) in parse(&text) {
        let set_in_env = std::env::var(name).is_ok_and(|v| !v.trim().is_empty());
        if !set_in_env && !value.is_empty() {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}

/// `KEY=value` lines (optional `export`, quotes, comments), allowlisted keys only.
fn parse(text: &str) -> Vec<(&'static str, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            let (key, value) = line.split_once('=')?;
            let name = *BAKED.iter().find(|name| **name == key.trim())?;
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            Some((name, value.to_owned()))
        })
        .collect()
}
