//! Where the Supabase project lives.
//!
//! The URL and the publishable (anon) key are baked in at build time from
//! `KIRK_SUPABASE_URL` / `KIRK_SUPABASE_ANON_KEY`; the same variables at run
//! time override them. Without both, sync is "not configured" and the app
//! says so instead of failing. The key is public by design (Row Level
//! Security protects the data); the service-role key must never be used here.

use std::fmt;

pub const URL_VAR: &str = "KIRK_SUPABASE_URL";
/// Supabase's current name for the public client key (`sb_publishable_…`).
pub const PUBLISHABLE_KEY_VAR: &str = "KIRK_SUPABASE_PUBLISHABLE_KEY";
/// Legacy name (the JWT "anon" key); still accepted.
pub const ANON_KEY_VAR: &str = "KIRK_SUPABASE_ANON_KEY";

/// The GitHub App's client id (public; see `crate::github::config`).
pub const GITHUB_CLIENT_ID_VAR: &str = "KIRK_GITHUB_CLIENT_ID";

/// The only variables ever read from a `.env` file. Anything else in it,
/// such as a secret/service-role key, is ignored and never enters the app.
const DOTENV_ALLOWED: [&str; 4] = [
    URL_VAR,
    PUBLISHABLE_KEY_VAR,
    ANON_KEY_VAR,
    GITHUB_CLIENT_ID_VAR,
];

/// Parses `KEY=value` lines (optional `export`, quotes, comments), keeping
/// only [`DOTENV_ALLOWED`] keys.
pub(crate) fn parse_dotenv(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").unwrap_or(line);
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if !DOTENV_ALLOWED.contains(&key) {
                return None;
            }
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .unwrap_or(value);
            Some((key.to_owned(), value.to_owned()))
        })
        .collect()
}

/// Debug builds read the repository's `.env` (next to `src-tauri`), so
/// `pnpm tauri dev` picks it up without exporting variables. Release builds
/// never read files: they use the process environment or compiled-in values.
pub(crate) fn dev_dotenv() -> std::collections::HashMap<String, String> {
    if !cfg!(debug_assertions) {
        return Default::default();
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
    std::fs::read_to_string(path)
        .map(|text| parse_dotenv(&text))
        .unwrap_or_default()
}

#[derive(Clone, PartialEq, Eq)]
pub struct SupabaseConfig {
    pub url: String,
    pub anon_key: String,
}

impl fmt::Debug for SupabaseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SupabaseConfig")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl SupabaseConfig {
    /// Process environment first, then (debug builds only) the repository's
    /// `.env`, then the values compiled in.
    pub fn from_env() -> Option<Self> {
        let dotenv = dev_dotenv();
        Self::from_sources(
            &|name| std::env::var(name).ok(),
            &|name| dotenv.get(name).cloned(),
            option_env!("KIRK_SUPABASE_URL"),
            option_env!("KIRK_SUPABASE_PUBLISHABLE_KEY").or(option_env!("KIRK_SUPABASE_ANON_KEY")),
        )
    }

    fn from_sources(
        env: &dyn Fn(&str) -> Option<String>,
        dotenv: &dyn Fn(&str) -> Option<String>,
        built_url: Option<&str>,
        built_key: Option<&str>,
    ) -> Option<Self> {
        let lookup = |name: &str| {
            env(name)
                .filter(|v| !v.trim().is_empty())
                .or_else(|| dotenv(name).filter(|v| !v.trim().is_empty()))
        };
        let key = lookup(PUBLISHABLE_KEY_VAR).or_else(|| lookup(ANON_KEY_VAR));
        Self::resolve(lookup(URL_VAR), key, built_url, built_key)
    }

    fn resolve(
        runtime_url: Option<String>,
        runtime_key: Option<String>,
        built_url: Option<&str>,
        built_key: Option<&str>,
    ) -> Option<Self> {
        let pick = |runtime: Option<String>, built: Option<&str>| {
            runtime
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    built
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                })
        };
        Some(Self {
            url: pick(runtime_url, built_url)?,
            anon_key: pick(runtime_key, built_key)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Option<String> {
        Some(v.to_owned())
    }

    #[test]
    fn runtime_values_override_build_values() {
        let config = SupabaseConfig::resolve(
            s("http://run"),
            s("run-key"),
            Some("http://built"),
            Some("built-key"),
        )
        .unwrap();
        assert_eq!(config.url, "http://run");
        assert_eq!(config.anon_key, "run-key");
    }

    #[test]
    fn build_values_are_used_when_runtime_is_unset_or_blank() {
        let config =
            SupabaseConfig::resolve(None, s("  "), Some("http://built"), Some("built-key"))
                .unwrap();
        assert_eq!(config.url, "http://built");
        assert_eq!(config.anon_key, "built-key");
    }

    #[test]
    fn missing_url_or_key_means_not_configured() {
        assert_eq!(SupabaseConfig::resolve(None, None, None, Some("key")), None);
        assert_eq!(
            SupabaseConfig::resolve(s("http://run"), None, None, None),
            None
        );
    }

    #[test]
    fn publishable_key_name_is_preferred_over_the_anon_name() {
        let env = |name: &str| match name {
            PUBLISHABLE_KEY_VAR => s("sb_publishable_x"),
            ANON_KEY_VAR => s("legacy-anon"),
            URL_VAR => s("http://run"),
            _ => None,
        };
        let config = SupabaseConfig::from_sources(&env, &|_| None, None, None).unwrap();
        assert_eq!(config.anon_key, "sb_publishable_x");
    }

    #[test]
    fn anon_name_still_works() {
        let env = |name: &str| match name {
            ANON_KEY_VAR => s("legacy-anon"),
            URL_VAR => s("http://run"),
            _ => None,
        };
        let config = SupabaseConfig::from_sources(&env, &|_| None, None, None).unwrap();
        assert_eq!(config.anon_key, "legacy-anon");
    }

    #[test]
    fn process_env_wins_over_dotenv_which_wins_over_build() {
        let dotenv = parse_dotenv(
            "KIRK_SUPABASE_URL=http://dotenv\nKIRK_SUPABASE_PUBLISHABLE_KEY=dotenv-key\n",
        );
        let from_dotenv = |name: &str| dotenv.get(name).cloned();
        let env = |name: &str| (name == URL_VAR).then(|| "http://process".to_owned());
        let config =
            SupabaseConfig::from_sources(&env, &from_dotenv, Some("http://built"), Some("built"))
                .unwrap();
        assert_eq!(config.url, "http://process");
        assert_eq!(config.anon_key, "dotenv-key");
    }

    #[test]
    fn dotenv_parser_keeps_only_the_public_supabase_values() {
        let vars = parse_dotenv(
            "# comment\n\
             KIRK_SUPABASE_URL = \"https://x.supabase.co\"\r\n\
             KIRK_SUPABASE_PUBLISHABLE_KEY='sb_publishable_abc'\n\
             KIRK_SUPABASE_SECRET_KEY=sb_secret_never\n\
             export KIRK_SUPABASE_ANON_KEY=anon\n\
             KIRK_GITHUB_CLIENT_SECRET=never\n\
             garbage line\n",
        );
        assert_eq!(
            vars.get(URL_VAR).map(String::as_str),
            Some("https://x.supabase.co")
        );
        assert_eq!(
            vars.get(PUBLISHABLE_KEY_VAR).map(String::as_str),
            Some("sb_publishable_abc")
        );
        assert_eq!(vars.get(ANON_KEY_VAR).map(String::as_str), Some("anon"));
        assert!(!vars.values().any(|v| v.contains("sb_secret")));
        assert!(!vars.values().any(|v| v == "never"));
        assert_eq!(vars.len(), 3);
    }

    #[test]
    fn dotenv_parser_also_keeps_the_github_client_id() {
        let vars = parse_dotenv("KIRK_GITHUB_CLIENT_ID=Iv23liExample\n");
        assert_eq!(
            vars.get(GITHUB_CLIENT_ID_VAR).map(String::as_str),
            Some("Iv23liExample")
        );
    }

    #[test]
    fn debug_hides_the_key() {
        let config = SupabaseConfig::resolve(s("http://run"), s("secret"), None, None).unwrap();
        assert!(!format!("{config:?}").contains("secret"));
    }
}
