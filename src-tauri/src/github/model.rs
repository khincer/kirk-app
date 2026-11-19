//! GitHub data as the app uses it, and the device-flow and token shapes.
//!
//! Types that hold tokens or the device code implement `Debug` by hand so
//! those values never reach a log.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A repository the user can read and the GitHub App is installed on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub id: u64,
    /// `owner/name`
    pub full_name: String,
    pub name: String,
    pub owner: String,
    pub private: bool,
    pub html_url: String,
    pub description: Option<String>,
    pub language: Option<String>,
    /// RFC 3339, as GitHub sends it.
    pub updated_at: String,
}

/// An open pull request that asks for the user's review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub id: u64,
    pub title: String,
    /// `owner/name`
    pub repo: String,
    pub number: u64,
    pub author: Option<String>,
    pub html_url: String,
    /// RFC 3339, as GitHub sends it.
    pub updated_at: String,
    pub draft: bool,
}

/// The last fetched results, cached as JSON in the local store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub login: Option<String>,
    pub repos: Vec<Repo>,
    pub review_queue: Vec<PullRequest>,
    /// RFC 3339 time of the fetch.
    pub fetched_at: Option<String>,
}

/// The reply to `POST /login/device/code`.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// Secret-ish: only the app polls with it, it is never shown or logged.
    pub device_code: String,
    /// What the user types at `verification_uri` (e.g. `WDJB-MJHT`).
    pub user_code: String,
    pub verification_uri: String,
    /// Seconds until the codes expire (usually 900).
    pub expires_in: u64,
    /// Minimum seconds between polls (usually 5).
    pub interval: u64,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

/// Tokens issued by a successful poll or a refresh.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenGrant {
    pub access_token: String,
    /// Present when the App has expiring user tokens (the default).
    pub refresh_token: Option<String>,
    /// Seconds the access token lives (28800).
    pub expires_in: Option<i64>,
    /// Seconds the refresh token lives (15897600).
    pub refresh_token_expires_in: Option<i64>,
}

impl fmt::Debug for TokenGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenGrant")
            .field("expires_in", &self.expires_in)
            .field("refresh_token_expires_in", &self.refresh_token_expires_in)
            .finish_non_exhaustive()
    }
}

/// One answer of the token endpoint while the device flow waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    /// `authorization_pending`: the user has not entered the code yet.
    Pending,
    /// `slow_down`: poll less often; `interval` is the new minimum, if sent.
    SlowDown {
        interval: Option<u64>,
    },
    Granted(TokenGrant),
}

/// What the app keeps in secure storage (never in SQLite or Supabase).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubToken {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix seconds at which `access_token` expires.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Unix seconds at which `refresh_token` expires.
    #[serde(default)]
    pub refresh_expires_at: Option<i64>,
    /// The GitHub login, once known.
    #[serde(default)]
    pub login: Option<String>,
}

impl fmt::Debug for GitHubToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubToken")
            .field("login", &self.login)
            .field("expires_at", &self.expires_at)
            .field("refresh_expires_at", &self.refresh_expires_at)
            .finish_non_exhaustive()
    }
}

impl GitHubToken {
    /// The stored form of `grant`, received at `now_secs`.
    pub fn from_grant(grant: TokenGrant, now_secs: i64, login: Option<String>) -> Self {
        Self {
            access_token: grant.access_token,
            refresh_token: grant.refresh_token,
            expires_at: grant.expires_in.map(|secs| now_secs + secs),
            refresh_expires_at: grant.refresh_token_expires_in.map(|secs| now_secs + secs),
            login,
        }
    }

    /// True once the access token is within `margin_secs` of expiring.
    /// Tokens without an expiry never expire on their own.
    pub fn expires_within(&self, now_secs: i64, margin_secs: i64) -> bool {
        self.expires_at
            .is_some_and(|at| now_secs + margin_secs >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant() -> TokenGrant {
        TokenGrant {
            access_token: "ghu_secretaccess".into(),
            refresh_token: Some("ghr_secretrefresh".into()),
            expires_in: Some(28_800),
            refresh_token_expires_in: Some(15_897_600),
        }
    }

    #[test]
    fn debug_never_prints_tokens_or_the_device_code() {
        let token = GitHubToken::from_grant(grant(), 1_000, Some("octocat".into()));
        let device = DeviceCode {
            device_code: "secretdevice".into(),
            user_code: "WDJB-MJHT".into(),
            verification_uri: "https://github.com/login/device".into(),
            expires_in: 900,
            interval: 5,
        };
        for shown in [
            format!("{token:?}"),
            format!("{:?}", grant()),
            format!("{device:?}"),
            format!("{:?}", PollOutcome::Granted(grant())),
        ] {
            assert!(!shown.contains("secret"), "leaked in {shown}");
        }
        assert!(format!("{token:?}").contains("octocat"));
    }

    #[test]
    fn a_grant_becomes_absolute_expiries() {
        let token = GitHubToken::from_grant(grant(), 1_000, None);
        assert_eq!(token.access_token, "ghu_secretaccess");
        assert_eq!(token.refresh_token.as_deref(), Some("ghr_secretrefresh"));
        assert_eq!(token.expires_at, Some(29_800));
        assert_eq!(token.refresh_expires_at, Some(15_898_600));
    }

    #[test]
    fn expiry_uses_a_margin_and_tokens_without_expiry_never_expire() {
        let token = GitHubToken::from_grant(grant(), 0, None);
        assert!(!token.expires_within(28_000, 60));
        assert!(token.expires_within(28_741, 60));
        let forever = GitHubToken {
            expires_at: None,
            ..token
        };
        assert!(!forever.expires_within(i64::MAX / 2, 60));
    }
}
