//! A [`SyncTransport`] that signs every call with the session's access
//! token, refreshing it before expiry and once more after an HTTP 401.

use std::cell::RefCell;

use super::SyncResult;
use super::session::SessionManager;
use super::transport::{PushOutcome, SyncTransport};
use crate::core::store::{PushChange, RemoteFieldValue};

/// A transport whose bearer token can be swapped between calls.
pub trait TokenTransport: SyncTransport + Send {
    fn set_access_token(&mut self, access_token: &str);
}

impl SyncTransport for Box<dyn TokenTransport> {
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome> {
        (**self).push(changes)
    }

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<Vec<RemoteFieldValue>> {
        (**self).pull(cursor, limit)
    }
}

impl TokenTransport for Box<dyn TokenTransport> {
    fn set_access_token(&mut self, access_token: &str) {
        (**self).set_access_token(access_token);
    }
}

pub struct AuthedTransport<'a, T> {
    inner: RefCell<T>,
    session: &'a SessionManager,
}

impl<'a, T: TokenTransport> AuthedTransport<'a, T> {
    pub fn new(inner: T, session: &'a SessionManager) -> Self {
        Self {
            inner: RefCell::new(inner),
            session,
        }
    }

    /// Runs `call` with a fresh token; on 401 refreshes once and retries
    /// once. A second 401 is returned as is.
    fn call<R>(&self, call: impl Fn(&T) -> SyncResult<R>) -> SyncResult<R> {
        let token = self.session.access_token()?;
        let mut inner = self.inner.borrow_mut();
        inner.set_access_token(&token);
        match call(&inner) {
            Err(err) if err.is_unauthorized() => {
                let fresh = self.session.refresh_after_unauthorized(&token)?;
                inner.set_access_token(&fresh);
                call(&inner)
            }
            other => other,
        }
    }
}

impl<T: TokenTransport> SyncTransport for AuthedTransport<'_, T> {
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome> {
        self.call(|t| t.push(changes))
    }

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<Vec<RemoteFieldValue>> {
        self.call(|t| t.pull(cursor, limit))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::sync::clock::ManualClock;
    use crate::sync::secrets::MemorySecretStore;
    use crate::sync::testing::{FakeAuth, FakeServer};

    fn signed_in() -> (Arc<FakeAuth>, Arc<FakeServer>, SessionManager) {
        let clock = Arc::new(ManualClock::at(1_800_000_000_000));
        let auth = Arc::new(FakeAuth::new(clock.clone()));
        auth.add_user("me@example.com", "correct horse");
        let session = SessionManager::new(auth.clone(), Arc::new(MemorySecretStore::new()), clock);
        session.sign_in("me@example.com", "correct horse").unwrap();
        let server = FakeServer::new(auth.clone());
        (auth, server, session)
    }

    #[test]
    fn a_401_refreshes_once_and_retries_once() {
        let (auth, server, session) = signed_in();
        // The server stops accepting the token the client believes is fresh.
        auth.reject_all_access_tokens();

        let transport = AuthedTransport::new(server.connect(), &session);
        assert!(transport.pull(0, 10).unwrap().is_empty());
        assert_eq!(auth.count("refresh"), 1);
        // The refreshed token is reused for the next call.
        transport.pull(0, 10).unwrap();
        assert_eq!(auth.count("refresh"), 1);
    }

    #[test]
    fn a_second_401_is_returned_without_looping() {
        let (auth, server, session) = signed_in();
        auth.reject_all_access_tokens();
        // Every token, even a refreshed one, is refused.
        struct AlwaysUnauthorized;
        impl SyncTransport for AlwaysUnauthorized {
            fn push(&self, _: &[PushChange]) -> SyncResult<PushOutcome> {
                unreachable!()
            }
            fn pull(&self, _: i64, _: usize) -> SyncResult<Vec<RemoteFieldValue>> {
                Err(crate::sync::SyncError::Auth {
                    status: 401,
                    code: None,
                    message: "nope".into(),
                })
            }
        }
        impl TokenTransport for AlwaysUnauthorized {
            fn set_access_token(&mut self, _: &str) {}
        }
        drop(server);

        let transport = AuthedTransport::new(AlwaysUnauthorized, &session);
        assert!(transport.pull(0, 10).unwrap_err().is_unauthorized());
        assert_eq!(auth.count("refresh"), 1);
    }

    #[test]
    fn a_rejected_refresh_ends_the_session() {
        let (auth, server, session) = signed_in();
        auth.reject_all_access_tokens();
        auth.revoke_all_refresh_tokens();

        let transport = AuthedTransport::new(server.connect(), &session);
        assert!(transport.pull(0, 10).unwrap_err().is_auth());
        assert_eq!(session.identity(), None);
        assert!(session.expired());
    }
}
