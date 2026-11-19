//! Email/password client for Supabase Auth (GoTrue), behind the [`AuthApi`]
//! port so session logic can be tested with a fake.
//!
//! Persisting sessions is the job of [`super::SessionManager`].

use std::fmt;

use chrono::Utc;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::supabase::{Api, check, http_client};
use super::{SyncError, SyncResult};

#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub user_id: Uuid,
    pub email: String,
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
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize)]
struct WireSession {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_at: Option<i64>,
    expires_in: Option<i64>,
    user: Option<WireUser>,
}

/// A successful sign-up reply with no access token means the account exists
/// but must confirm its email before it can sign in.
fn sign_up_outcome(wire: WireSession) -> SyncResult<Session> {
    if wire.access_token.is_none() {
        return Err(SyncError::Auth {
            status: 200,
            code: Some("email_not_confirmed".into()),
            message: "Account created. Confirm your email address, then sign in.".into(),
        });
    }
    wire.into_session()
}

impl WireSession {
    fn into_session(self) -> SyncResult<Session> {
        let missing = |what: &str| SyncError::Protocol(format!("auth response without {what}"));
        let expires_at = match (self.expires_at, self.expires_in) {
            (Some(at), _) => at,
            (None, Some(secs)) => Utc::now().timestamp() + secs,
            (None, None) => return Err(missing("expiry")),
        };
        let user = self.user.ok_or_else(|| missing("user"))?;
        Ok(Session {
            access_token: self.access_token.ok_or_else(|| missing("access token"))?,
            refresh_token: self.refresh_token.ok_or_else(|| missing("refresh token"))?,
            user_id: user.id,
            email: user.email.unwrap_or_default(),
            expires_at,
        })
    }
}

impl AuthClient {
    /// `base_url` is the project URL, `api_key` the anon/publishable key.
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> SyncResult<Self> {
        Ok(Self {
            http: http_client()?,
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
        let wire: WireSession = check(response, Api::Auth)?.json()?;
        wire.into_session()
    }

    /// Creates an account and returns its session. Where email
    /// confirmation is enabled the server creates the account but returns no
    /// session; that is reported as `email_not_confirmed`.
    pub fn sign_up(&self, email: &str, password: &str) -> SyncResult<Session> {
        let response = self
            .http
            .post(self.url("signup"))
            .header("apikey", &self.api_key)
            .json(&json!({ "email": email, "password": password }))
            .send()?;
        sign_up_outcome(check(response, Api::Auth)?.json()?)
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
    pub fn sign_out(&self, access_token: &str) -> SyncResult<()> {
        let response = self
            .http
            .post(self.url("logout"))
            .header("apikey", &self.api_key)
            .bearer_auth(access_token)
            .send()?;
        check(response, Api::Auth)?;
        Ok(())
    }
}

/// The auth operations [`super::SessionManager`] needs.
pub trait AuthApi: Send + Sync {
    fn sign_up(&self, email: &str, password: &str) -> SyncResult<Session>;
    fn sign_in(&self, email: &str, password: &str) -> SyncResult<Session>;
    fn refresh(&self, refresh_token: &str) -> SyncResult<Session>;
    /// Revokes the session's refresh tokens on the server.
    fn sign_out(&self, access_token: &str) -> SyncResult<()>;
}

impl AuthApi for AuthClient {
    fn sign_up(&self, email: &str, password: &str) -> SyncResult<Session> {
        AuthClient::sign_up(self, email, password)
    }

    fn sign_in(&self, email: &str, password: &str) -> SyncResult<Session> {
        AuthClient::sign_in(self, email, password)
    }

    fn refresh(&self, refresh_token: &str) -> SyncResult<Session> {
        AuthClient::refresh(self, refresh_token)
    }

    fn sign_out(&self, access_token: &str) -> SyncResult<()> {
        AuthClient::sign_out(self, access_token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_up_without_session_means_confirmation_pending() {
        // GoTrue's reply when "Confirm email" is on: the user, no tokens.
        let body = r#"{"id":"7b3c1f2e-0000-4000-8000-000000000001","email":"a@b.c","confirmation_sent_at":"2026-11-18T12:00:00Z"}"#;
        let wire: WireSession = serde_json::from_str(body).unwrap();
        match sign_up_outcome(wire) {
            Err(SyncError::Auth { code, .. }) => {
                assert_eq!(code.as_deref(), Some("email_not_confirmed"))
            }
            other => panic!("expected email_not_confirmed, got {other:?}"),
        }
    }

    #[test]
    fn session_debug_never_prints_tokens() {
        let session = Session {
            access_token: "secret-access".into(),
            refresh_token: "secret-refresh".into(),
            user_id: Uuid::nil(),
            email: "a@example.com".into(),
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
