//! The GitHub connection: device-flow state machine, token refresh and the
//! cached results.
//!
//! - `connect_start` asks GitHub for a device code and polls on a background
//!   thread, honoring the interval, `slow_down` and the code's expiry.
//! - Every connect, cancel and disconnect bumps an epoch; work that started
//!   under an older epoch (a poll thread, a refresh in flight) drops its
//!   result instead of resurrecting a token or a cache.
//! - `refresh` fetches the login, repositories and review queue. A 401
//!   refreshes the token once and retries once; failures that may pass
//!   (offline, rate limited, 5xx) keep the cache and mark it stale.
//! - Token use is serialized: a refresh rotates the refresh token, so two at
//!   once would invalidate each other.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

use super::api::GitHubApi;
use super::model::{DeviceCode, GitHubToken, PollOutcome, PullRequest, Repo, Snapshot, TokenGrant};
use super::tokens::TokenStore;
use super::{DeviceFlowError, GitHubError, GitHubResult};
use crate::core::store::{Store, StoreResult};
use crate::sync::Clock;

/// Automatic refresh cadence while connected.
pub const REFRESH_EVERY: Duration = Duration::from_secs(10 * 60);
/// Refresh the access token this long before it expires.
const EXPIRY_MARGIN_SECS: i64 = 60;
/// `slow_down` adds this much to the poll interval.
const SLOW_DOWN_SECS: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubState {
    NotConfigured,
    Disconnected,
    Connecting,
    Connected,
    Error,
}

/// `get_github_status` and the `github-status` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubStatus {
    pub state: GitHubState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// While connecting: the code to type at `verification_uri`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification_uri: Option<String>,
    /// While connecting: RFC 3339 instant the code expires.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// RFC 3339 time of the cached data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_updated_at: Option<String>,
    /// The last refresh failed: the data shown is older than it should be.
    pub stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl GitHubStatus {
    pub fn of(state: GitHubState) -> Self {
        Self {
            state,
            login: None,
            user_code: None,
            verification_uri: None,
            expires_at: None,
            last_updated_at: None,
            stale: false,
            message: None,
        }
    }
}

/// What `github_connect_start` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectStart {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_at: String,
}

/// `get_github_data` / `github_refresh`: the cached results.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubData {
    pub repos: Vec<Repo>,
    pub review_queue: Vec<PullRequest>,
    pub fetched_at: Option<String>,
    pub stale: bool,
}

/// Waits between polls and refreshes (a manual clock in tests).
pub trait Sleeper: Send + Sync {
    fn sleep(&self, duration: Duration);
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub type StatusSink = Box<dyn Fn(&GitHubStatus) + Send + Sync>;

pub struct GitHubServiceConfig {
    /// `None` when this build has no GitHub App client id.
    pub client_id: Option<String>,
    pub api: Arc<dyn GitHubApi>,
    pub tokens: Arc<dyn TokenStore>,
    pub store: Arc<Mutex<Store>>,
    pub clock: Arc<dyn Clock>,
    pub sleeper: Arc<dyn Sleeper>,
    /// Receives every status change (the Tauri `github-status` event).
    pub on_status: StatusSink,
}

struct Inner {
    status: GitHubStatus,
    epoch: u64,
}

pub struct GitHubService {
    client_id: Option<String>,
    api: Arc<dyn GitHubApi>,
    tokens: Arc<dyn TokenStore>,
    store: Arc<Mutex<Store>>,
    clock: Arc<dyn Clock>,
    sleeper: Arc<dyn Sleeper>,
    on_status: StatusSink,
    inner: Mutex<Inner>,
    token_use: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn rfc3339(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl GitHubService {
    pub fn new(config: GitHubServiceConfig) -> Arc<Self> {
        let state = if config.client_id.is_some() {
            GitHubState::Disconnected
        } else {
            GitHubState::NotConfigured
        };
        Arc::new(Self {
            client_id: config.client_id,
            api: config.api,
            tokens: config.tokens,
            store: config.store,
            clock: config.clock,
            sleeper: config.sleeper,
            on_status: config.on_status,
            inner: Mutex::new(Inner {
                status: GitHubStatus::of(state),
                epoch: 0,
            }),
            token_use: Mutex::new(()),
        })
    }

    pub fn is_configured(&self) -> bool {
        self.client_id.is_some()
    }

    pub fn status(&self) -> GitHubStatus {
        lock(&self.inner).status.clone()
    }

    /// Restores a stored connection (no network).
    pub fn start(&self) {
        if !self.is_configured() {
            return;
        }
        let restored = self.tokens.load();
        let cached = self.snapshot().ok().flatten().unwrap_or_default();
        let status = {
            let mut inner = lock(&self.inner);
            inner.status = match restored {
                Ok(Some(token)) => GitHubStatus {
                    login: token.login.or(cached.login),
                    last_updated_at: cached.fetched_at,
                    ..GitHubStatus::of(GitHubState::Connected)
                },
                Ok(None) => GitHubStatus::of(GitHubState::Disconnected),
                Err(err) => GitHubStatus {
                    message: Some(format!("The GitHub sign-in could not be read: {err}")),
                    ..GitHubStatus::of(GitHubState::Error)
                },
            };
            inner.status.clone()
        };
        self.emit(&status);
    }

    /// Refreshes now (when connected) and then every [`REFRESH_EVERY`].
    pub fn spawn_worker(self: &Arc<Self>) -> std::thread::JoinHandle<()> {
        let this = self.clone();
        std::thread::spawn(move || {
            loop {
                if this.is_connected() {
                    // The outcome is in the status.
                    let _ = this.refresh();
                }
                this.sleeper.sleep(REFRESH_EVERY);
            }
        })
    }

    fn is_connected(&self) -> bool {
        matches!(
            self.status().state,
            GitHubState::Connected | GitHubState::Error
        ) && matches!(self.tokens.load(), Ok(Some(_)))
    }

    /// Starts a device-flow sign-in and polls for it on a background thread.
    pub fn connect_start(self: &Arc<Self>) -> GitHubResult<ConnectStart> {
        let (epoch, device, start) = self.begin_connect()?;
        let this = self.clone();
        std::thread::spawn(move || this.run_device_flow(epoch, device));
        Ok(start)
    }

    /// Requests the device code and enters `connecting`.
    pub fn begin_connect(&self) -> GitHubResult<(u64, DeviceCode, ConnectStart)> {
        let client_id = self
            .client_id
            .as_deref()
            .ok_or(GitHubError::NotConfigured)?;
        let device = self.api.request_device_code(client_id)?;
        let expires_at = rfc3339(self.clock.now_ms() + device.expires_in as i64 * 1000);
        let start = ConnectStart {
            user_code: device.user_code.clone(),
            verification_uri: device.verification_uri.clone(),
            expires_at: expires_at.clone(),
        };
        let (epoch, status) = {
            let mut inner = lock(&self.inner);
            inner.epoch += 1;
            inner.status = GitHubStatus {
                user_code: Some(start.user_code.clone()),
                verification_uri: Some(start.verification_uri.clone()),
                expires_at: Some(expires_at),
                ..GitHubStatus::of(GitHubState::Connecting)
            };
            (inner.epoch, inner.status.clone())
        };
        self.emit(&status);
        Ok((epoch, device, start))
    }

    /// Polls until the user authorizes, the code expires, the flow fails or
    /// the connect is cancelled (a newer epoch).
    pub fn run_device_flow(&self, epoch: u64, device: DeviceCode) {
        let Some(client_id) = self.client_id.clone() else {
            return;
        };
        let deadline = self.clock.now_ms() + device.expires_in as i64 * 1000;
        let mut interval = device.interval.max(1);
        loop {
            self.sleeper.sleep(Duration::from_secs(interval));
            if lock(&self.inner).epoch != epoch {
                return;
            }
            if self.clock.now_ms() >= deadline {
                let (state, message) = device_failure(&DeviceFlowError::Expired);
                self.end_connect(epoch, state, message);
                return;
            }
            match self.api.poll_token(&client_id, &device.device_code) {
                Ok(PollOutcome::Pending) => {}
                Ok(PollOutcome::SlowDown { interval: next }) => {
                    interval = next.unwrap_or(0).max(interval + SLOW_DOWN_SECS);
                }
                Ok(PollOutcome::Granted(grant)) => {
                    self.complete_connect(epoch, grant);
                    return;
                }
                // Offline for a moment: keep trying until the code expires.
                Err(err) if err.is_transient() => {}
                Err(GitHubError::DeviceFlow(err)) => {
                    let (state, message) = device_failure(&err);
                    self.end_connect(epoch, state, message);
                    return;
                }
                Err(err) => {
                    self.end_connect(
                        epoch,
                        GitHubState::Error,
                        format!("GitHub sign-in failed: {err}"),
                    );
                    return;
                }
            }
        }
    }

    fn end_connect(&self, epoch: u64, state: GitHubState, message: String) {
        let status = {
            let mut inner = lock(&self.inner);
            if inner.epoch != epoch {
                return;
            }
            inner.status = GitHubStatus {
                message: Some(message),
                ..GitHubStatus::of(state)
            };
            inner.status.clone()
        };
        self.emit(&status);
    }

    /// Stores the new token, then fetches (which also learns the login).
    fn complete_connect(&self, epoch: u64, grant: TokenGrant) {
        let token = GitHubToken::from_grant(grant, self.clock.now_secs(), None);
        let status = {
            let _use = lock(&self.token_use);
            let mut inner = lock(&self.inner);
            if inner.epoch != epoch {
                return;
            }
            inner.status = match self.tokens.save(&token) {
                Ok(()) => {
                    // A new connection never shows another account's results.
                    let _ = self.with_store(|store| store.clear_github_cache());
                    GitHubStatus::of(GitHubState::Connected)
                }
                Err(err) => GitHubStatus {
                    message: Some(format!("The GitHub sign-in could not be saved: {err}")),
                    ..GitHubStatus::of(GitHubState::Error)
                },
            };
            inner.status.clone()
        };
        self.emit(&status);
        if status.state == GitHubState::Connected {
            // The outcome is in the status.
            let _ = self.refresh();
        }
    }

    /// Stops a pending device-flow sign-in.
    pub fn cancel_connect(&self) -> GitHubStatus {
        let status = {
            let mut inner = lock(&self.inner);
            if inner.status.state != GitHubState::Connecting {
                return inner.status.clone();
            }
            inner.epoch += 1;
            inner.status = self.resting_status();
            inner.status.clone()
        };
        self.emit(&status);
        status
    }

    /// The status without a flow running: connected when a token exists.
    fn resting_status(&self) -> GitHubStatus {
        if !self.is_configured() {
            return GitHubStatus::of(GitHubState::NotConfigured);
        }
        match self.tokens.load() {
            Ok(Some(token)) => GitHubStatus {
                login: token.login,
                ..GitHubStatus::of(GitHubState::Connected)
            },
            _ => GitHubStatus::of(GitHubState::Disconnected),
        }
    }

    /// Deletes the token and the cache (also on sign-out).
    pub fn disconnect(&self) -> GitHubResult<GitHubStatus> {
        self.forget(None, None)
    }

    /// Ends the connection unless a newer epoch already replaced `epoch`.
    fn forget(&self, epoch: Option<u64>, message: Option<String>) -> GitHubResult<GitHubStatus> {
        let (status, cleared, wiped) = {
            let mut inner = lock(&self.inner);
            if epoch.is_some_and(|e| e != inner.epoch) {
                return Ok(inner.status.clone());
            }
            inner.epoch += 1;
            let cleared = self.tokens.clear();
            let wiped = self.with_store(|store| store.clear_github_cache());
            let state = if self.is_configured() {
                GitHubState::Disconnected
            } else {
                GitHubState::NotConfigured
            };
            inner.status = GitHubStatus {
                message,
                ..GitHubStatus::of(state)
            };
            (inner.status.clone(), cleared, wiped)
        };
        self.emit(&status);
        cleared?;
        wiped?;
        Ok(status)
    }

    /// The cached results; empty before the first fetch.
    pub fn data(&self) -> GitHubResult<GitHubData> {
        let snapshot = self.snapshot()?.unwrap_or_default();
        Ok(GitHubData {
            repos: snapshot.repos,
            review_queue: snapshot.review_queue,
            fetched_at: snapshot.fetched_at,
            stale: self.status().stale,
        })
    }

    /// Fetches the login, repositories and review queue and caches them.
    /// Transient failures keep the cache, mark it stale and still return it.
    pub fn refresh(&self) -> GitHubResult<GitHubData> {
        let client_id = self.client_id.clone().ok_or(GitHubError::NotConfigured)?;
        let use_guard = lock(&self.token_use);
        let epoch = lock(&self.inner).epoch;
        let token = self.tokens.load()?.ok_or(GitHubError::NotConnected)?;
        let fetched = self.fetch(&client_id, epoch, token);
        drop(use_guard);
        match fetched {
            Ok(snapshot) => {
                let json = serde_json::to_string(&snapshot)
                    .map_err(|err| GitHubError::Protocol(err.to_string()))?;
                let status = {
                    let mut inner = lock(&self.inner);
                    if inner.epoch != epoch {
                        return Err(GitHubError::NotConnected);
                    }
                    self.with_store(|store| store.set_github_cache(&json))?;
                    inner.status = GitHubStatus {
                        login: snapshot.login.clone(),
                        last_updated_at: snapshot.fetched_at.clone(),
                        ..GitHubStatus::of(GitHubState::Connected)
                    };
                    inner.status.clone()
                };
                self.emit(&status);
                self.data()
            }
            Err(GitHubError::Reauthorize) => {
                self.forget(Some(epoch), Some(REAUTHORIZE.into()))?;
                Err(GitHubError::Reauthorize)
            }
            Err(err) => {
                let transient = err.is_transient();
                let status = {
                    let mut inner = lock(&self.inner);
                    if inner.epoch != epoch {
                        return Err(err);
                    }
                    inner.status.state = if transient {
                        GitHubState::Connected
                    } else {
                        GitHubState::Error
                    };
                    inner.status.stale = true;
                    inner.status.message = Some(refresh_failure(&err));
                    inner.status.clone()
                };
                self.emit(&status);
                if transient { self.data() } else { Err(err) }
            }
        }
    }

    /// One round of API calls with at most one token refresh.
    fn fetch(&self, client_id: &str, epoch: u64, token: GitHubToken) -> GitHubResult<Snapshot> {
        let mut token = token;
        let mut rotated = false;
        if token.expires_within(self.clock.now_secs(), EXPIRY_MARGIN_SECS) {
            token = self.rotate(client_id, epoch, &token)?;
            rotated = true;
        }
        let login = self.call(client_id, epoch, &mut token, &mut rotated, |api, t| {
            api.login(t)
        })?;
        let repos = self.call(client_id, epoch, &mut token, &mut rotated, |api, t| {
            api.repos(t)
        })?;
        let review_queue = self.call(client_id, epoch, &mut token, &mut rotated, |api, t| {
            api.review_queue(t)
        })?;
        if token.login.as_deref() != Some(login.as_str()) {
            token.login = Some(login.clone());
            self.save_token(epoch, &token)?;
        }
        Ok(Snapshot {
            login: Some(login),
            repos,
            review_queue,
            fetched_at: Some(rfc3339(self.clock.now_ms())),
        })
    }

    /// Runs one API call; a 401 refreshes the token once and retries once.
    fn call<T>(
        &self,
        client_id: &str,
        epoch: u64,
        token: &mut GitHubToken,
        rotated: &mut bool,
        run: impl Fn(&dyn GitHubApi, &str) -> GitHubResult<T>,
    ) -> GitHubResult<T> {
        match run(&*self.api, &token.access_token) {
            Err(GitHubError::Unauthorized) if !*rotated => {
                *token = self.rotate(client_id, epoch, token)?;
                *rotated = true;
                run(&*self.api, &token.access_token).map_err(|err| match err {
                    GitHubError::Unauthorized => GitHubError::Reauthorize,
                    other => other,
                })
            }
            Err(GitHubError::Unauthorized) => Err(GitHubError::Reauthorize),
            other => other,
        }
    }

    /// Exchanges the refresh token; both tokens rotate.
    fn rotate(
        &self,
        client_id: &str,
        epoch: u64,
        token: &GitHubToken,
    ) -> GitHubResult<GitHubToken> {
        let refresh = token
            .refresh_token
            .as_deref()
            .ok_or(GitHubError::Reauthorize)?;
        let grant = self.api.refresh(client_id, refresh)?;
        let rotated = GitHubToken::from_grant(grant, self.clock.now_secs(), token.login.clone());
        self.save_token(epoch, &rotated)?;
        Ok(rotated)
    }

    /// Saves unless the connection was replaced or ended meanwhile.
    fn save_token(&self, epoch: u64, token: &GitHubToken) -> GitHubResult<()> {
        let inner = lock(&self.inner);
        if inner.epoch != epoch {
            return Err(GitHubError::NotConnected);
        }
        Ok(self.tokens.save(token)?)
    }

    fn snapshot(&self) -> GitHubResult<Option<Snapshot>> {
        let json = self.with_store(|store| store.github_cache())?;
        // A cache that does not decode (an older format) is simply refetched.
        Ok(json.and_then(|json| serde_json::from_str(&json).ok()))
    }

    fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> StoreResult<T>) -> GitHubResult<T> {
        let mut store = self
            .store
            .lock()
            .map_err(|_| GitHubError::StoreUnavailable)?;
        Ok(f(&mut store)?)
    }

    fn emit(&self, status: &GitHubStatus) {
        (self.on_status)(status);
    }
}

const REAUTHORIZE: &str = "Your GitHub sign-in expired. Connect again to see your repositories.";

fn device_failure(err: &DeviceFlowError) -> (GitHubState, String) {
    match err {
        DeviceFlowError::Expired => (
            GitHubState::Error,
            "The code expired before it was entered. Connect again for a new code.".into(),
        ),
        DeviceFlowError::Denied => (
            GitHubState::Disconnected,
            "Access was denied on GitHub. Connect again to retry.".into(),
        ),
        DeviceFlowError::Disabled => (
            GitHubState::Error,
            "This GitHub App does not allow device sign-in. Turn on Device Flow in the app settings."
                .into(),
        ),
        DeviceFlowError::Other(code) => (
            GitHubState::Error,
            format!("GitHub refused the sign-in ({code})."),
        ),
    }
}

fn refresh_failure(err: &GitHubError) -> String {
    match err {
        GitHubError::Network(_) => "You're offline. Showing the last saved results.".into(),
        GitHubError::RateLimited { .. } => {
            "GitHub's rate limit was reached. Showing the last saved results until it resets."
                .into()
        }
        GitHubError::Http { status, .. } if *status >= 500 => {
            "GitHub is not responding. Showing the last saved results.".into()
        }
        other => format!("GitHub could not be refreshed: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::testing::{CLIENT_ID, ClockSleeper, Failure, FakeGitHub, Poll};
    use crate::github::tokens::MemoryTokenStore;
    use crate::sync::clock::ManualClock;

    /// 2026-11-18T09:00:00Z
    const START_MS: i64 = 1_794_992_400_000;

    struct World {
        github: Arc<FakeGitHub>,
        tokens: Arc<MemoryTokenStore>,
        store: Arc<Mutex<Store>>,
        clock: Arc<ManualClock>,
        sleeper: Arc<ClockSleeper>,
        events: Arc<Mutex<Vec<GitHubStatus>>>,
        service: Arc<GitHubService>,
    }

    impl World {
        fn new() -> Self {
            Self::with_client(Some(CLIENT_ID))
        }

        fn with_client(client_id: Option<&str>) -> Self {
            let github = FakeGitHub::new();
            let tokens = Arc::new(MemoryTokenStore::new());
            let store = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
            let clock = Arc::new(ManualClock::at(START_MS));
            let sleeper = ClockSleeper::new(clock.clone());
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink = events.clone();
            let service = GitHubService::new(GitHubServiceConfig {
                client_id: client_id.map(str::to_owned),
                api: github.clone(),
                tokens: tokens.clone(),
                store: store.clone(),
                clock: clock.clone(),
                sleeper: sleeper.clone(),
                on_status: Box::new(move |status| sink.lock().unwrap().push(status.clone())),
            });
            Self {
                github,
                tokens,
                store,
                clock,
                sleeper,
                events,
                service,
            }
        }

        /// Runs a whole device flow on this thread with the given polls.
        fn connect(&self, polls: Vec<Poll>) -> ConnectStart {
            self.github.script_polls(polls);
            let (epoch, device, start) = self.service.begin_connect().unwrap();
            self.service.run_device_flow(epoch, device);
            start
        }

        fn connected(&self) {
            self.connect(vec![Poll::Grant]);
            assert_eq!(self.service.status().state, GitHubState::Connected);
        }

        fn stored(&self) -> Option<GitHubToken> {
            self.tokens.load().unwrap()
        }

        fn cache(&self) -> Option<String> {
            self.store.lock().unwrap().github_cache().unwrap()
        }

        fn last_event(&self) -> GitHubStatus {
            self.events.lock().unwrap().last().cloned().unwrap()
        }
    }

    #[test]
    fn without_a_client_id_github_is_not_configured() {
        let world = World::with_client(None);
        world.service.start();
        assert_eq!(world.service.status().state, GitHubState::NotConfigured);
        assert!(matches!(
            world.service.begin_connect(),
            Err(GitHubError::NotConfigured)
        ));
        assert_eq!(world.github.count("device_code"), 0);
        assert_eq!(
            serde_json::to_value(world.service.status()).unwrap(),
            serde_json::json!({ "state": "not_configured", "stale": false })
        );
    }

    #[test]
    fn begin_connect_shows_the_code_until_it_expires() {
        let world = World::new();
        let (_, _, start) = world.service.begin_connect().unwrap();
        assert_eq!(
            start,
            ConnectStart {
                user_code: "WDJB-MJHT".into(),
                verification_uri: "https://github.com/login/device".into(),
                expires_at: "2026-11-18T09:15:00Z".into(),
            }
        );
        let status = world.service.status();
        assert_eq!(world.last_event(), status);
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::json!({
                "state": "connecting",
                "userCode": "WDJB-MJHT",
                "verificationUri": "https://github.com/login/device",
                "expiresAt": "2026-11-18T09:15:00Z",
                "stale": false,
            })
        );
    }

    #[test]
    fn pending_polls_wait_the_interval_then_connect_and_fetch() {
        let world = World::new();
        world.connect(vec![Poll::Pending, Poll::Pending, Poll::Grant]);

        assert_eq!(world.sleeper.slept_secs(), vec![5, 5, 5]);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Connected);
        assert_eq!(status.login.as_deref(), Some("octocat"));
        assert_eq!(status.user_code, None);
        assert!(!status.stale);
        assert_eq!(
            status.last_updated_at.as_deref(),
            Some("2026-11-18T09:00:15Z")
        );

        let token = world.stored().unwrap();
        assert_eq!(token.access_token, "ghu_1");
        assert_eq!(token.login.as_deref(), Some("octocat"));
        let data = world.service.data().unwrap();
        assert_eq!(data.repos, world.github.repos);
        assert_eq!(data.review_queue, world.github.queue);
        assert_eq!(data.fetched_at.as_deref(), Some("2026-11-18T09:00:15Z"));
        assert!(!data.stale);
        assert_eq!(world.last_event(), status);
    }

    #[test]
    fn slow_down_increases_the_interval() {
        let world = World::new();
        world.connect(vec![
            Poll::SlowDown(Some(10)),
            Poll::Pending,
            Poll::SlowDown(None),
            Poll::Grant,
        ]);
        assert_eq!(world.sleeper.slept_secs(), vec![5, 10, 10, 15]);
        assert_eq!(world.service.status().state, GitHubState::Connected);
    }

    #[test]
    fn a_network_error_while_polling_keeps_polling() {
        let world = World::new();
        world.connect(vec![Poll::Offline, Poll::Grant]);
        assert_eq!(world.service.status().state, GitHubState::Connected);
    }

    #[test]
    fn the_code_expires_when_nobody_enters_it() {
        let world = World::new();
        // Nothing scripted: every poll is pending.
        world.connect(vec![]);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Error);
        assert!(status.message.unwrap().contains("expired"));
        assert_eq!(status.user_code, None);
        assert!(world.github.count("poll") < 900 / 5);
        assert_eq!(world.stored(), None);
    }

    #[test]
    fn an_expired_token_error_ends_the_flow() {
        let world = World::new();
        world.connect(vec![Poll::Error(DeviceFlowError::Expired)]);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Error);
        assert!(status.message.unwrap().contains("expired"));
        assert_eq!(world.github.count("poll"), 1);
    }

    #[test]
    fn a_denied_request_returns_to_disconnected() {
        let world = World::new();
        world.connect(vec![Poll::Pending, Poll::Error(DeviceFlowError::Denied)]);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Disconnected);
        assert!(status.message.unwrap().contains("denied"));
        assert_eq!(world.stored(), None);
    }

    #[test]
    fn a_disabled_device_flow_is_explained() {
        let world = World::new();
        world.connect(vec![Poll::Error(DeviceFlowError::Disabled)]);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Error);
        assert!(status.message.unwrap().contains("Device Flow"));
    }

    #[test]
    fn a_cancelled_flow_ignores_a_late_grant() {
        let world = World::new();
        world.github.script_polls([Poll::Grant]);
        let (epoch, device, _) = world.service.begin_connect().unwrap();
        let status = world.service.cancel_connect();
        assert_eq!(status.state, GitHubState::Disconnected);
        assert_eq!(status.user_code, None);

        world.service.run_device_flow(epoch, device);
        assert_eq!(world.github.count("poll"), 0);
        assert_eq!(world.stored(), None);
        assert_eq!(world.service.status().state, GitHubState::Disconnected);
    }

    #[test]
    fn start_restores_a_stored_connection() {
        let world = World::new();
        world.connected();
        let restarted = World::new();
        restarted.tokens.save(&world.stored().unwrap()).unwrap();
        restarted.service.start();
        let status = restarted.service.status();
        assert_eq!(status.state, GitHubState::Connected);
        assert_eq!(status.login.as_deref(), Some("octocat"));
    }

    #[test]
    fn a_401_refreshes_the_token_once_and_retries() {
        let world = World::new();
        world.connected();
        world.github.expire_access_tokens();

        let data = world.service.refresh().unwrap();

        assert!(!data.stale);
        assert_eq!(world.github.count("refresh"), 1);
        let token = world.stored().unwrap();
        assert_eq!(token.access_token, "ghu_2");
        assert_eq!(token.refresh_token.as_deref(), Some("ghr_2"));
        let used = world.github.used_tokens();
        // Initial fetch with ghu_1, the rejected call, then the retry and the
        // rest of the fetch with the rotated token.
        assert_eq!(used[3], "ghu_1");
        assert!(used[4..].iter().all(|t| t == "ghu_2"));
    }

    #[test]
    fn a_second_401_after_refreshing_asks_to_reconnect() {
        let world = World::new();
        world.connected();
        world.github.fail_next_api(Failure::Unauthorized);
        world.github.fail_next_api(Failure::Unauthorized);

        assert!(matches!(
            world.service.refresh(),
            Err(GitHubError::Reauthorize)
        ));
        assert_eq!(world.github.count("refresh"), 1);
        assert_eq!(world.service.status().state, GitHubState::Disconnected);
        assert_eq!(world.stored(), None);
    }

    #[test]
    fn an_expiring_access_token_is_refreshed_before_use() {
        let world = World::new();
        world.connected();
        world.clock.advance(8 * 3600 * 1000);

        world.service.refresh().unwrap();

        assert_eq!(world.github.count("refresh"), 1);
        assert!(world.github.used_tokens()[3..].iter().all(|t| t == "ghu_2"));
    }

    #[test]
    fn a_rejected_refresh_token_disconnects_and_clears_everything() {
        let world = World::new();
        world.connected();
        world.github.expire_access_tokens();
        world.github.reject_refresh();

        assert!(matches!(
            world.service.refresh(),
            Err(GitHubError::Reauthorize)
        ));
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Disconnected);
        assert!(status.message.unwrap().contains("Connect again"));
        assert_eq!(world.stored(), None);
        assert_eq!(world.cache(), None);
    }

    #[test]
    fn rate_limits_keep_the_cache_and_mark_it_stale() {
        let world = World::new();
        world.connected();
        let before = world.service.data().unwrap();
        world.clock.advance(60_000);
        world.github.fail_next_api(Failure::RateLimited);

        let data = world.service.refresh().unwrap();

        assert!(data.stale);
        assert_eq!(data.repos, before.repos);
        assert_eq!(data.fetched_at, before.fetched_at);
        let status = world.service.status();
        assert_eq!(status.state, GitHubState::Connected);
        assert!(status.stale);
        assert!(status.message.unwrap().contains("limit"));
        assert_eq!(status.last_updated_at, before.fetched_at);

        // The next successful refresh clears the stale mark.
        let data = world.service.refresh().unwrap();
        assert!(!data.stale);
        assert_eq!(data.fetched_at.as_deref(), Some("2026-11-18T09:01:05Z"));
        assert!(!world.service.status().stale);
        assert_eq!(world.service.status().message, None);
    }

    #[test]
    fn offline_and_server_errors_also_keep_the_cache() {
        for failure in [Failure::Offline, Failure::Server] {
            let world = World::new();
            world.connected();
            world.github.fail_next_api(failure);
            let data = world.service.refresh().unwrap();
            assert!(data.stale, "{failure:?}");
            assert_eq!(data.repos.len(), 2);
            assert!(world.service.status().stale);
        }
    }

    #[test]
    fn refresh_without_a_connection_fails() {
        let world = World::new();
        assert!(matches!(
            world.service.refresh(),
            Err(GitHubError::NotConnected)
        ));
    }

    #[test]
    fn data_before_the_first_fetch_is_empty() {
        let world = World::new();
        assert_eq!(world.service.data().unwrap(), GitHubData::default());
        assert_eq!(
            serde_json::to_value(GitHubData::default()).unwrap(),
            serde_json::json!({ "repos": [], "reviewQueue": [], "fetchedAt": null, "stale": false })
        );
    }

    #[test]
    fn disconnect_deletes_the_token_and_the_cache() {
        let world = World::new();
        world.connected();
        assert!(world.cache().is_some());

        let status = world.service.disconnect().unwrap();

        assert_eq!(status.state, GitHubState::Disconnected);
        assert_eq!(status.login, None);
        assert_eq!(world.stored(), None);
        assert_eq!(world.cache(), None);
        assert_eq!(world.service.data().unwrap(), GitHubData::default());
        assert_eq!(world.last_event(), status);
    }

    #[test]
    fn disconnect_without_configuration_still_clears_the_token() {
        let world = World::with_client(None);
        world
            .tokens
            .save(&GitHubToken::from_grant(world.github.issue(), 0, None))
            .unwrap();
        let status = world.service.disconnect().unwrap();
        assert_eq!(status.state, GitHubState::NotConfigured);
        assert_eq!(world.stored(), None);
    }

    #[test]
    fn a_wiped_store_drops_the_cached_data() {
        let world = World::new();
        world.connected();
        world.store.lock().unwrap().wipe_all().unwrap();
        assert_eq!(world.service.data().unwrap().repos, vec![]);
    }
}
