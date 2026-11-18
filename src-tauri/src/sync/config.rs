//! Where the Supabase project lives.
//!
//! The URL and the publishable (anon) key are baked in at build time from
//! `KIRK_SUPABASE_URL` / `KIRK_SUPABASE_ANON_KEY`; the same variables at run
//! time override them. Without both, sync is "not configured" and the app
//! says so instead of failing. The key is public by design (Row Level
//! Security protects the data); the service-role key must never be used here.

use std::fmt;

pub const URL_VAR: &str = "KIRK_SUPABASE_URL";
pub const ANON_KEY_VAR: &str = "KIRK_SUPABASE_ANON_KEY";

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
    /// Runtime environment first, then the values compiled in.
    pub fn from_env() -> Option<Self> {
        Self::resolve(
            std::env::var(URL_VAR).ok(),
            std::env::var(ANON_KEY_VAR).ok(),
            option_env!("KIRK_SUPABASE_URL"),
            option_env!("KIRK_SUPABASE_ANON_KEY"),
        )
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
    fn debug_hides_the_key() {
        let config = SupabaseConfig::resolve(s("http://run"), s("secret"), None, None).unwrap();
        assert!(!format!("{config:?}").contains("secret"));
    }
}
