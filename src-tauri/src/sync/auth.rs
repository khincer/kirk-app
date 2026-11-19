//! Email/password client for Supabase Auth (GoTrue).
//!
//! Sessions are kept in memory only; persisting them in OS-protected storage
//! is a later slice.

use std::fmt;
use std::time::Duration;

use chrono::Utc;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::supabase::check;
use super::{SyncError, SyncResult};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: Uuid,
    /// Unix seconds at which the access token expires.
    pub expires_at: i64,
}

impl Session {
    /// True once the access token is within `margin_secs` of expiring.
    pub fn expires_within(&self, margin_secs: i64) -> bool {
        Utc::now().timestamp() + margin_secs >= self.expires_at
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("user_id", &self.user_id)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

pub struct AuthClient {
    http: Client,
    base_url: String,
    api_key: String,
}

impl fmt::Debug for AuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct WireUser {
    id: Uuid,
}

#[derive(Deserialize)]
struct WireSession {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_at: Option<i64>,
    expires_in: Option<i64>,
    user: Option<WireUser>,
}

impl WireSession {
    fn into_session(self) -> SyncResult<Session> {
        let missing = |what: &str| SyncError::Protocol(format!("auth response without {what}"));
        let expires_at = match (self.expires_at, self.expires_in) {
            (Some(at), _) => at,
            (None, Some(secs)) => Utc::now().timestamp() + secs,
            (None, None) => return Err(missing("expiry")),
        };
        Ok(Session {
            access_token: self.access_token.ok_or_else(|| missing("access token"))?,
            refresh_token: self.refresh_token.ok_or_else(|| missing("refresh token"))?,
            user_id: self.user.ok_or_else(|| missing("user"))?.id,
            expires_at,
        })
    }
}

impl AuthClient {
    /// `base_url` is the project URL, `api_key` the anon/publishable key.
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> SyncResult<Self> {
        Ok(Self {
            http: Client::builder().timeout(TIMEOUT).build()?,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}/auth/v1/{path}", self.base_url)
    }

    fn post_session(&self, path: &str, body: serde_json::Value) -> SyncResult<Session> {
        let response = self
            .http
            .post(self.url(path))
            .header("apikey", &self.api_key)
            .json(&body)
            .send()?;
        let wire: WireSession = check(response)?.json()?;
        wire.into_session()
    }

    /// Creates an account and returns its session. Only works where email
    /// confirmation is disabled (local development and tests).
    pub fn sign_up(&self, email: &str, password: &str) -> SyncResult<Session> {
        self.post_session("signup", json!({ "email": email, "password": password }))
            .map_err(|err| match err {
                SyncError::Protocol(_) => SyncError::Protocol(
                    "sign-up returned no session (email confirmation enabled?)".into(),
                ),
                other => other,
            })
    }

    pub fn sign_in(&self, email: &str, password: &str) -> SyncResult<Session> {
        self.post_session(
            "token?grant_type=password",
            json!({ "email": email, "password": password }),
        )
    }

    pub fn refresh(&self, refresh_token: &str) -> SyncResult<Session> {
        self.post_session(
            "token?grant_type=refresh_token",
            json!({ "refresh_token": refresh_token }),
        )
    }

    /// Revokes the session's refresh tokens. The access token itself stays
    /// valid until it expires (JWTs cannot be recalled).
    pub fn sign_out(&self, session: &Session) -> SyncResult<()> {
        let response = self
            .http
            .post(self.url("logout"))
            .header("apikey", &self.api_key)
            .bearer_auth(&session.access_token)
            .send()?;
        check(response)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_debug_never_prints_tokens() {
        let session = Session {
            access_token: "secret-access".into(),
            refresh_token: "secret-refresh".into(),
            user_id: Uuid::nil(),
            expires_at: 0,
        };
        let shown = format!("{session:?}");
        assert!(!shown.contains("secret"));
        assert!(session.expires_within(0));
    }

    #[test]
    fn wire_session_falls_back_to_expires_in() {
        let wire: WireSession = serde_json::from_value(json!({
            "access_token": "a", "refresh_token": "r", "expires_in": 3600,
            "user": { "id": "11111111-1111-4111-8111-111111111111" }
        }))
        .unwrap();
        let session = wire.into_session().unwrap();
        assert!(!session.expires_within(60));
    }

    #[test]
    fn wire_session_without_tokens_is_a_protocol_error() {
        let wire: WireSession =
            serde_json::from_value(json!({ "id": "11111111-1111-4111-8111-111111111111" }))
                .unwrap();
        assert!(matches!(wire.into_session(), Err(SyncError::Protocol(_))));
    }
}
