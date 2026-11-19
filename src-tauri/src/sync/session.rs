//! The signed-in session: sign-up, sign-in, restore on start, token refresh
//! and sign-out, persisted through a [`SecretStore`].
//!
//! Offline rules: a stored session keeps the user signed in even when its
//! access token cannot be refreshed because the network is down; only a
//! refresh the server *rejects* ends the session.

use std::sync::{Arc, Mutex, MutexGuard};

use uuid::Uuid;

use super::auth::{AuthApi, Session};
use super::clock::Clock;
use super::secrets::{SecretStore, StoredSession};
use super::{SyncError, SyncResult};

/// Refresh this long before the access token expires.
pub const REFRESH_MARGIN_SECS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub user_id: Uuid,
    pub email: String,
}

/// Outcome of [`SessionManager::restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restore {
    /// No stored session.
    SignedOut,
    /// Signed in with a usable access token.
    Ready(Identity),
    /// Signed in from the stored session, but the token could not be
    /// refreshed (network or server down). Sync waits for the connection.
    Offline(Identity),
    /// The stored session was rejected by the server; it was removed.
    Expired,
}

struct Tokens {
    access_token: Option<String>,
    refresh_token: String,
    expires_at: i64,
}

enum State {
    SignedOut { expired: bool },
    SignedIn { identity: Identity, tokens: Tokens },
}

pub struct SessionManager {
    auth: Arc<dyn AuthApi>,
    secrets: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    /// Held across a refresh call: refresh tokens rotate, so two concurrent
    /// refreshes with the same token would fail one another.
    refresh_lock: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl SessionManager {
    pub fn new(
        auth: Arc<dyn AuthApi>,
        secrets: Arc<dyn SecretStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            auth,
            secrets,
            clock,
            state: Mutex::new(State::SignedOut { expired: false }),
            refresh_lock: Mutex::new(()),
        }
    }

    pub fn identity(&self) -> Option<Identity> {
        match &*lock(&self.state) {
            State::SignedIn { identity, .. } => Some(identity.clone()),
            State::SignedOut { .. } => None,
        }
    }

    /// True after the server rejected the session (until the next sign-in).
    pub fn expired(&self) -> bool {
        matches!(&*lock(&self.state), State::SignedOut { expired: true })
    }

    /// Loads the stored session without any network call. A corrupt entry
    /// is removed and counts as signed out.
    pub fn load_cached(&self) -> SyncResult<Option<Identity>> {
        let stored = match self.secrets.load() {
            Ok(stored) => stored,
            Err(super::SecretError::Corrupt(_)) => {
                self.secrets.clear()?;
                None
            }
            Err(err) => return Err(err.into()),
        };
        let Some(stored) = stored else {
            *lock(&self.state) = State::SignedOut { expired: false };
            return Ok(None);
        };
        let identity = Identity {
            user_id: stored.user_id,
            email: stored.email,
        };
        *lock(&self.state) = State::SignedIn {
            identity: identity.clone(),
            tokens: Tokens {
                access_token: stored.access_token,
                refresh_token: stored.refresh_token,
                expires_at: stored.expires_at.unwrap_or(0),
            },
        };
        Ok(Some(identity))
    }

    /// Loads the stored session and makes sure its access token is usable,
    /// refreshing it if it expired.
    pub fn restore(&self) -> SyncResult<Restore> {
        let Some(identity) = self.load_cached()? else {
            return Ok(Restore::SignedOut);
        };
        match self.access_token() {
            Ok(_) => Ok(Restore::Ready(identity)),
            Err(err) if err.is_auth() => Ok(Restore::Expired),
            Err(SyncError::Network(_) | SyncError::Server { .. }) => Ok(Restore::Offline(identity)),
            Err(err) => Err(err),
        }
    }

    pub fn sign_in(&self, email: &str, password: &str) -> SyncResult<Identity> {
        let session = self.auth.sign_in(email.trim(), password)?;
        self.adopt(session)
    }

    pub fn sign_up(&self, email: &str, password: &str) -> SyncResult<Identity> {
        let session = self.auth.sign_up(email.trim(), password)?;
        self.adopt(session)
    }

    fn adopt(&self, session: Session) -> SyncResult<Identity> {
        let identity = Identity {
            user_id: session.user_id,
            email: session.email.clone(),
        };
        self.persist(&identity, &session)?;
        *lock(&self.state) = State::SignedIn {
            identity: identity.clone(),
            tokens: Tokens {
                access_token: Some(session.access_token),
                refresh_token: session.refresh_token,
                expires_at: session.expires_at,
            },
        };
        Ok(identity)
    }

    fn persist(&self, identity: &Identity, session: &Session) -> SyncResult<()> {
        self.secrets.save(&StoredSession {
            user_id: identity.user_id,
            email: identity.email.clone(),
            refresh_token: session.refresh_token.clone(),
            access_token: Some(session.access_token.clone()),
            expires_at: Some(session.expires_at),
        })?;
        Ok(())
    }

    /// A usable access token, refreshed first when it is missing or within
    /// [`REFRESH_MARGIN_SECS`] of expiring.
    pub fn access_token(&self) -> SyncResult<String> {
        if let Some(token) = self.fresh_token(None)? {
            return Ok(token);
        }
        self.refresh(None)
    }

    /// Called after the server answered 401 to `rejected`: refreshes once,
    /// unless another caller already replaced that token.
    pub fn refresh_after_unauthorized(&self, rejected: &str) -> SyncResult<String> {
        self.refresh(Some(rejected))
    }

    /// The current token if it is fresh and is not `rejected`.
    fn fresh_token(&self, rejected: Option<&str>) -> SyncResult<Option<String>> {
        let now = self.clock.now_secs();
        match &*lock(&self.state) {
            State::SignedOut { .. } => Err(SyncError::NotSignedIn),
            State::SignedIn { tokens, .. } => Ok(tokens
                .access_token
                .as_ref()
                .filter(|t| Some(t.as_str()) != rejected)
                .filter(|_| now + REFRESH_MARGIN_SECS < tokens.expires_at)
                .cloned()),
        }
    }

    fn refresh(&self, rejected: Option<&str>) -> SyncResult<String> {
        let _refreshing = lock(&self.refresh_lock);
        // Another caller may have refreshed while this one waited.
        if let Some(token) = self.fresh_token(rejected)? {
            return Ok(token);
        }
        let (identity, refresh_token) = match &*lock(&self.state) {
            State::SignedIn { identity, tokens } => {
                (identity.clone(), tokens.refresh_token.clone())
            }
            State::SignedOut { .. } => return Err(SyncError::NotSignedIn),
        };
        match self.auth.refresh(&refresh_token) {
            Ok(session) => {
                if session.user_id != identity.user_id {
                    return Err(SyncError::Protocol(
                        "refresh returned a different user".into(),
                    ));
                }
                let token = session.access_token.clone();
                self.persist(&identity, &session)?;
                if let State::SignedIn { tokens, .. } = &mut *lock(&self.state) {
                    *tokens = Tokens {
                        access_token: Some(session.access_token),
                        refresh_token: session.refresh_token,
                        expires_at: session.expires_at,
                    };
                }
                Ok(token)
            }
            Err(err) if err.is_auth() => {
                // The server ended the session: forget it, keep local data.
                self.secrets.clear()?;
                *lock(&self.state) = State::SignedOut { expired: true };
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    /// Forgets the session locally and, best effort, revokes it on the
    /// server (skipped when the access token is already stale; revocation
    /// failures, e.g. offline, are ignored).
    pub fn sign_out(&self) -> SyncResult<()> {
        let previous =
            std::mem::replace(&mut *lock(&self.state), State::SignedOut { expired: false });
        let result = self.secrets.clear();
        if let State::SignedIn { tokens, .. } = previous {
            let fresh = self.clock.now_secs() + REFRESH_MARGIN_SECS < tokens.expires_at;
            if let (Some(access), true) = (tokens.access_token, fresh) {
                let _ = self.auth.sign_out(&access);
            }
        }
        Ok(result?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::clock::ManualClock;
    use crate::sync::secrets::MemorySecretStore;
    use crate::sync::testing::{FakeAuth, TOKEN_TTL_SECS};

    const START_MS: i64 = 1_800_000_000_000;

    struct Fixture {
        clock: Arc<ManualClock>,
        auth: Arc<FakeAuth>,
        secrets: Arc<MemorySecretStore>,
    }

    impl Fixture {
        fn new() -> Self {
            let clock = Arc::new(ManualClock::at(START_MS));
            Self {
                auth: Arc::new(FakeAuth::new(clock.clone())),
                clock,
                secrets: Arc::new(MemorySecretStore::new()),
            }
        }

        fn manager(&self) -> SessionManager {
            SessionManager::new(self.auth.clone(), self.secrets.clone(), self.clock.clone())
        }

        /// A device that signed in once and was then closed.
        fn signed_in_earlier(&self) -> Identity {
            self.auth.add_user("me@example.com", "correct horse");
            self.manager()
                .sign_in("me@example.com", "correct horse")
                .unwrap()
        }
    }

    #[test]
    fn sign_in_persists_the_session() {
        let f = Fixture::new();
        let identity = f.signed_in_earlier();
        let stored = f.secrets.load().unwrap().unwrap();
        assert_eq!(stored.user_id, identity.user_id);
        assert_eq!(stored.email, "me@example.com");
        assert!(stored.access_token.is_some());
    }

    #[test]
    fn wrong_password_is_an_auth_error_and_stores_nothing() {
        let f = Fixture::new();
        f.auth.add_user("me@example.com", "correct horse");
        let err = f.manager().sign_in("me@example.com", "nope").unwrap_err();
        assert_eq!(err.auth_code(), Some("invalid_credentials"));
        assert_eq!(f.secrets.load().unwrap(), None);
    }

    #[test]
    fn restore_with_a_valid_session_needs_no_network() {
        let f = Fixture::new();
        let identity = f.signed_in_earlier();
        f.auth.set_offline(true);

        let session = f.manager();
        assert_eq!(session.restore().unwrap(), Restore::Ready(identity));
        assert_eq!(f.auth.count("refresh"), 0);
    }

    #[test]
    fn restore_with_an_expired_session_refreshes_and_stores_the_rotated_token() {
        let f = Fixture::new();
        let identity = f.signed_in_earlier();
        let before = f.secrets.load().unwrap().unwrap();
        f.clock.advance(TOKEN_TTL_SECS * 1000);

        let session = f.manager();
        assert_eq!(session.restore().unwrap(), Restore::Ready(identity));
        assert_eq!(f.auth.count("refresh"), 1);
        let after = f.secrets.load().unwrap().unwrap();
        assert_ne!(after.refresh_token, before.refresh_token);
        let token = session.access_token().unwrap();
        assert_eq!(f.auth.user_for_access(&token), Some(after.user_id));
    }

    #[test]
    fn restore_with_an_unrefreshable_session_signs_out_and_forgets_it() {
        let f = Fixture::new();
        f.signed_in_earlier();
        f.clock.advance(TOKEN_TTL_SECS * 1000);
        f.auth.revoke_all_refresh_tokens();

        let session = f.manager();
        assert_eq!(session.restore().unwrap(), Restore::Expired);
        assert_eq!(session.identity(), None);
        assert!(session.expired());
        assert_eq!(f.secrets.load().unwrap(), None);
    }

    #[test]
    fn offline_start_keeps_the_cached_identity() {
        let f = Fixture::new();
        let identity = f.signed_in_earlier();
        f.clock.advance(TOKEN_TTL_SECS * 1000);
        f.auth.set_offline(true);

        let session = f.manager();
        assert_eq!(
            session.restore().unwrap(),
            Restore::Offline(identity.clone())
        );
        assert_eq!(session.identity(), Some(identity));
        assert!(
            f.secrets.load().unwrap().is_some(),
            "session kept for later"
        );
        assert!(session.access_token().unwrap_err().is_network());

        // Back online: the next request refreshes.
        f.auth.set_offline(false);
        assert!(session.access_token().is_ok());
    }

    #[test]
    fn restore_without_a_stored_session_is_signed_out() {
        let f = Fixture::new();
        assert_eq!(f.manager().restore().unwrap(), Restore::SignedOut);
    }

    #[test]
    fn access_token_refreshes_shortly_before_expiry() {
        let f = Fixture::new();
        f.auth.add_user("me@example.com", "correct horse");
        let session = f.manager();
        session.sign_in("me@example.com", "correct horse").unwrap();
        let first = session.access_token().unwrap();
        f.clock
            .advance((TOKEN_TTL_SECS - REFRESH_MARGIN_SECS - 1) * 1000);
        assert_eq!(session.access_token().unwrap(), first);
        f.clock.advance(2000);
        assert_ne!(session.access_token().unwrap(), first);
        assert_eq!(f.auth.count("refresh"), 1);
    }

    #[test]
    fn refresh_after_unauthorized_reuses_a_token_another_caller_refreshed() {
        let f = Fixture::new();
        f.auth.add_user("me@example.com", "correct horse");
        let session = f.manager();
        session.sign_in("me@example.com", "correct horse").unwrap();
        let rejected = session.access_token().unwrap();

        let fresh = session.refresh_after_unauthorized(&rejected).unwrap();
        assert_ne!(fresh, rejected);
        // A second caller that also saw the old token gets the new one.
        assert_eq!(
            session.refresh_after_unauthorized(&rejected).unwrap(),
            fresh
        );
        assert_eq!(f.auth.count("refresh"), 1);
    }

    #[test]
    fn sign_out_revokes_and_forgets_the_session() {
        let f = Fixture::new();
        f.auth.add_user("me@example.com", "correct horse");
        let session = f.manager();
        session.sign_in("me@example.com", "correct horse").unwrap();
        let refresh = f.secrets.load().unwrap().unwrap().refresh_token;

        session.sign_out().unwrap();

        assert_eq!(session.identity(), None);
        assert!(!session.expired());
        assert_eq!(f.secrets.load().unwrap(), None);
        assert_eq!(f.auth.count("sign_out"), 1);
        assert!(f.auth.refresh(&refresh).is_err(), "revoked on the server");
    }

    #[test]
    fn sign_out_offline_still_forgets_the_session() {
        let f = Fixture::new();
        f.auth.add_user("me@example.com", "correct horse");
        let session = f.manager();
        session.sign_in("me@example.com", "correct horse").unwrap();
        f.auth.set_offline(true);

        session.sign_out().unwrap();
        assert_eq!(session.identity(), None);
        assert_eq!(f.secrets.load().unwrap(), None);
    }
}
