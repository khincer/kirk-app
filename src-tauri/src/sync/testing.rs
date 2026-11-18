//! Fakes for session and live-sync unit tests: an auth server that issues
//! and revokes tokens, and a data server that keeps one [`MemoryTransport`]
//! per user and answers 401 for tokens the auth server does not accept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use uuid::Uuid;

use super::auth::{AuthApi, Session};
use super::authed::TokenTransport;
use super::clock::Clock;
use super::memory::MemoryTransport;
use super::transport::{PushOutcome, SyncTransport};
use super::{SyncError, SyncResult};
use crate::core::store::{PushChange, RemoteFieldValue};

pub const TOKEN_TTL_SECS: i64 = 3600;

#[derive(Default)]
struct AuthState {
    users: HashMap<String, (String, Uuid)>,
    /// refresh token -> (user id, email)
    refresh: HashMap<String, (Uuid, String)>,
    /// access token -> (user id, expires at)
    access: HashMap<String, (Uuid, i64)>,
    next: u64,
    offline: bool,
    calls: Vec<&'static str>,
}

pub struct FakeAuth {
    clock: Arc<dyn Clock>,
    state: Mutex<AuthState>,
}

impl FakeAuth {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            state: Mutex::new(AuthState::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, AuthState> {
        self.state.lock().unwrap()
    }

    pub fn add_user(&self, email: &str, password: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.state()
            .users
            .insert(email.to_owned(), (password.to_owned(), id));
        id
    }

    pub fn set_offline(&self, offline: bool) {
        self.state().offline = offline;
    }

    /// Server-side revocation of every refresh token (e.g. password change).
    pub fn revoke_all_refresh_tokens(&self) {
        self.state().refresh.clear();
    }

    /// Makes every issued access token invalid on the server, as if the JWT
    /// secret rotated, while clients still believe they are fresh.
    pub fn reject_all_access_tokens(&self) {
        self.state().access.clear();
    }

    pub fn count(&self, call: &str) -> usize {
        self.state().calls.iter().filter(|c| **c == call).count()
    }

    /// The user an access token belongs to, if the server accepts it now.
    pub fn user_for_access(&self, token: &str) -> Option<Uuid> {
        let now = self.clock.now_secs();
        self.state()
            .access
            .get(token)
            .filter(|(_, expires_at)| *expires_at > now)
            .map(|(user, _)| *user)
    }

    fn issue(&self, state: &mut AuthState, user_id: Uuid, email: &str) -> Session {
        state.next += 1;
        let access = format!("access-{}", state.next);
        let refresh = format!("refresh-{}", state.next);
        let expires_at = self.clock.now_secs() + TOKEN_TTL_SECS;
        state.access.insert(access.clone(), (user_id, expires_at));
        state
            .refresh
            .insert(refresh.clone(), (user_id, email.to_owned()));
        Session {
            access_token: access,
            refresh_token: refresh,
            user_id,
            email: email.to_owned(),
            expires_at,
        }
    }

    fn enter(&self, call: &'static str) -> SyncResult<MutexGuard<'_, AuthState>> {
        let mut state = self.state();
        state.calls.push(call);
        if state.offline {
            return Err(SyncError::Network("connection refused".into()));
        }
        Ok(state)
    }
}

fn auth_error(status: u16, code: &str) -> SyncError {
    SyncError::Auth {
        status,
        code: Some(code.into()),
        message: code.replace('_', " "),
    }
}

impl AuthApi for FakeAuth {
    fn sign_up(&self, email: &str, password: &str) -> SyncResult<Session> {
        let mut state = self.enter("sign_up")?;
        if state.users.contains_key(email) {
            return Err(auth_error(422, "user_already_exists"));
        }
        let id = Uuid::new_v4();
        state
            .users
            .insert(email.to_owned(), (password.to_owned(), id));
        Ok(self.issue(&mut state, id, email))
    }

    fn sign_in(&self, email: &str, password: &str) -> SyncResult<Session> {
        let mut state = self.enter("sign_in")?;
        match state.users.get(email).cloned() {
            Some((stored, id)) if stored == password => Ok(self.issue(&mut state, id, email)),
            _ => Err(auth_error(400, "invalid_credentials")),
        }
    }

    fn refresh(&self, refresh_token: &str) -> SyncResult<Session> {
        let mut state = self.enter("refresh")?;
        // Rotation: a refresh token works once.
        match state.refresh.remove(refresh_token) {
            Some((id, email)) => Ok(self.issue(&mut state, id, &email)),
            None => Err(auth_error(400, "refresh_token_not_found")),
        }
    }

    fn sign_out(&self, access_token: &str) -> SyncResult<()> {
        let mut state = self.enter("sign_out")?;
        let Some((user, _)) = state.access.get(access_token).copied() else {
            return Err(auth_error(401, "bad_jwt"));
        };
        state.refresh.retain(|_, (id, _)| *id != user);
        Ok(())
    }
}

/// Data API fake: per-user rows, 401 for tokens the auth fake rejects.
pub struct FakeServer {
    auth: Arc<FakeAuth>,
    users: Mutex<HashMap<Uuid, Arc<MemoryTransport>>>,
    offline: Mutex<bool>,
}

impl FakeServer {
    pub fn new(auth: Arc<FakeAuth>) -> Arc<Self> {
        Arc::new(Self {
            auth,
            users: Mutex::new(HashMap::new()),
            offline: Mutex::new(false),
        })
    }

    pub fn set_offline(&self, offline: bool) {
        *self.offline.lock().unwrap() = offline;
    }

    pub fn rows_of(&self, user: Uuid) -> Arc<MemoryTransport> {
        self.users.lock().unwrap().entry(user).or_default().clone()
    }

    /// A client connection, as `SupabaseTransport` would be.
    pub fn connect(self: &Arc<Self>) -> FakeConnection {
        FakeConnection {
            server: self.clone(),
            token: String::new(),
        }
    }

    fn rows_for(&self, token: &str) -> SyncResult<Arc<MemoryTransport>> {
        if *self.offline.lock().unwrap() {
            return Err(SyncError::Network("connection refused".into()));
        }
        match self.auth.user_for_access(token) {
            Some(user) => Ok(self.rows_of(user)),
            None => Err(SyncError::Auth {
                status: 401,
                code: Some("PGRST301".into()),
                message: "JWT expired".into(),
            }),
        }
    }
}

pub struct FakeConnection {
    server: Arc<FakeServer>,
    token: String,
}

impl SyncTransport for FakeConnection {
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome> {
        self.server.rows_for(&self.token)?.push(changes)
    }

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<Vec<RemoteFieldValue>> {
        self.server.rows_for(&self.token)?.pull(cursor, limit)
    }
}

impl TokenTransport for FakeConnection {
    fn set_access_token(&mut self, access_token: &str) {
        self.token = access_token.to_owned();
    }
}
