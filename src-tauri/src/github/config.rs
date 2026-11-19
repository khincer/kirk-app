//! Which GitHub App the device-flow sign-in uses.
//!
//! Only the App's client id is needed: the device flow needs no client
//! secret and no callback URL, and the id is public. It comes from
//! `KIRK_GITHUB_CLIENT_ID` in the process environment, then (debug builds
//! only) the repository's `.env`, then the value compiled in. Without it,
//! GitHub is "not configured in this build".

use crate::sync::config::{GITHUB_CLIENT_ID_VAR, dev_dotenv};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubConfig {
    pub client_id: String,
}

impl GitHubConfig {
    /// Process environment first, then (debug builds only) the repository's
    /// `.env`, then the value compiled in.
    pub fn from_env() -> Option<Self> {
        let dotenv = dev_dotenv();
        Self::from_sources(
            &|name| std::env::var(name).ok(),
            &|name| dotenv.get(name).cloned(),
            option_env!("KIRK_GITHUB_CLIENT_ID"),
        )
    }

    fn from_sources(
        env: &dyn Fn(&str) -> Option<String>,
        dotenv: &dyn Fn(&str) -> Option<String>,
        built: Option<&str>,
    ) -> Option<Self> {
        let present = |v: String| {
            let v = v.trim().to_owned();
            (!v.is_empty()).then_some(v)
        };
        let client_id = env(GITHUB_CLIENT_ID_VAR)
            .and_then(present)
            .or_else(|| dotenv(GITHUB_CLIENT_ID_VAR).and_then(present))
            .or_else(|| built.map(str::to_owned).and_then(present))?;
        Some(Self { client_id })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::config::parse_dotenv;

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn process_env_wins_over_dotenv_which_wins_over_build() {
        let dotenv = parse_dotenv("KIRK_GITHUB_CLIENT_ID=Iv-dotenv\n");
        let from_dotenv = |name: &str| dotenv.get(name).cloned();
        let env = |name: &str| (name == GITHUB_CLIENT_ID_VAR).then(|| "Iv-process".to_owned());

        let pick = |env: &dyn Fn(&str) -> Option<String>,
                    dotenv: &dyn Fn(&str) -> Option<String>| {
            GitHubConfig::from_sources(env, dotenv, Some("Iv-built")).map(|c| c.client_id)
        };
        assert_eq!(pick(&env, &from_dotenv).as_deref(), Some("Iv-process"));
        assert_eq!(pick(&none, &from_dotenv).as_deref(), Some("Iv-dotenv"));
        assert_eq!(pick(&none, &none).as_deref(), Some("Iv-built"));
    }

    #[test]
    fn blank_values_are_ignored() {
        let blank = |_: &str| Some("  ".to_owned());
        let config = GitHubConfig::from_sources(&blank, &blank, Some(" Iv-built "));
        assert_eq!(config.map(|c| c.client_id).as_deref(), Some("Iv-built"));
    }

    #[test]
    fn missing_everywhere_means_not_configured() {
        assert_eq!(GitHubConfig::from_sources(&none, &none, None), None);
        assert_eq!(GitHubConfig::from_sources(&none, &none, Some("")), None);
    }
}
