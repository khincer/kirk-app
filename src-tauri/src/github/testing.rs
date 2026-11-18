//! Test doubles: a scripted fake GitHub and a sleeper that moves a manual
//! clock instead of waiting.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::api::GitHubApi;
use super::model::{DeviceCode, PollOutcome, PullRequest, Repo, TokenGrant};
use super::service::Sleeper;
use super::{DeviceFlowError, GitHubError, GitHubResult};
use crate::sync::clock::ManualClock;

/// One scripted answer of the token poll.
#[derive(Debug, Clone)]
pub enum Poll {
    Pending,
    SlowDown(Option<u64>),
    /// Issues fresh tokens.
    Grant,
    Error(DeviceFlowError),
    Offline,
}

/// A failure injected into the next REST API call.
#[derive(Debug, Clone, Copy)]
pub enum Failure {
    Offline,
    RateLimited,
    Unauthorized,
    Server,
}

impl Failure {
    fn error(self) -> GitHubError {
        match self {
            Self::Offline => GitHubError::Network("connection refused".into()),
            Self::RateLimited => GitHubError::RateLimited {
                retry_after_secs: Some(60),
            },
            Self::Unauthorized => GitHubError::Unauthorized,
            Self::Server => GitHubError::Http {
                status: 502,
                body: "bad gateway".into(),
            },
        }
    }
}

#[derive(Default)]
struct FakeState {
    polls: VecDeque<Poll>,
    issued: u32,
    valid_access: HashSet<String>,
    refresh_token: Option<String>,
    reject_refresh: bool,
    api_failures: VecDeque<Failure>,
    calls: Vec<&'static str>,
    /// Access tokens seen by API calls, in order.
    used_tokens: Vec<String>,
}

pub struct FakeGitHub {
    state: Mutex<FakeState>,
    pub login: String,
    pub repos: Vec<Repo>,
    pub queue: Vec<PullRequest>,
}

pub fn repo(name: &str) -> Repo {
    Repo {
        id: name.len() as u64,
        full_name: format!("octocat/{name}"),
        name: name.into(),
        owner: "octocat".into(),
        private: false,
        html_url: format!("https://github.com/octocat/{name}"),
        description: None,
        language: Some("Rust".into()),
        updated_at: "2026-11-18T08:00:00Z".into(),
    }
}

pub fn pull(title: &str, number: u64) -> PullRequest {
    PullRequest {
        id: number,
        title: title.into(),
        repo: "octocat/daymark".into(),
        number,
        author: Some("hubot".into()),
        html_url: format!("https://github.com/octocat/daymark/pull/{number}"),
        updated_at: "2026-11-18T07:00:00Z".into(),
        draft: false,
    }
}

pub const CLIENT_ID: &str = "Iv-test-client";

impl FakeGitHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            login: "octocat".into(),
            repos: vec![repo("daymark"), repo("hello")],
            queue: vec![pull("Fix the sync retry", 42)],
        })
    }

    fn state(&self) -> MutexGuard<'_, FakeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn script_polls(&self, polls: impl IntoIterator<Item = Poll>) {
        self.state().polls.extend(polls);
    }

    pub fn fail_next_api(&self, failure: Failure) {
        self.state().api_failures.push_back(failure);
    }

    /// GitHub stops accepting every access token issued so far.
    pub fn expire_access_tokens(&self) {
        self.state().valid_access.clear();
    }

    pub fn reject_refresh(&self) {
        self.state().reject_refresh = true;
    }

    pub fn count(&self, call: &str) -> usize {
        self.state().calls.iter().filter(|c| **c == call).count()
    }

    pub fn used_tokens(&self) -> Vec<String> {
        self.state().used_tokens.clone()
    }

    /// Mints tokens like a successful poll or refresh.
    pub fn issue(&self) -> TokenGrant {
        let mut state = self.state();
        state.issued += 1;
        let access = format!("ghu_{}", state.issued);
        let refresh = format!("ghr_{}", state.issued);
        state.valid_access.insert(access.clone());
        state.refresh_token = Some(refresh.clone());
        TokenGrant {
            access_token: access,
            refresh_token: Some(refresh),
            expires_in: Some(28_800),
            refresh_token_expires_in: Some(15_897_600),
        }
    }

    fn api_call(&self, name: &'static str, token: &str) -> GitHubResult<()> {
        let mut state = self.state();
        state.calls.push(name);
        state.used_tokens.push(token.to_owned());
        if let Some(failure) = state.api_failures.pop_front() {
            return Err(failure.error());
        }
        if !state.valid_access.contains(token) {
            return Err(GitHubError::Unauthorized);
        }
        Ok(())
    }
}

impl GitHubApi for FakeGitHub {
    fn request_device_code(&self, client_id: &str) -> GitHubResult<DeviceCode> {
        let mut state = self.state();
        state.calls.push("device_code");
        assert_eq!(client_id, CLIENT_ID);
        Ok(DeviceCode {
            device_code: "device-secret".into(),
            user_code: "WDJB-MJHT".into(),
            verification_uri: "https://github.com/login/device".into(),
            expires_in: 900,
            interval: 5,
        })
    }

    fn poll_token(&self, client_id: &str, device_code: &str) -> GitHubResult<PollOutcome> {
        assert_eq!((client_id, device_code), (CLIENT_ID, "device-secret"));
        let next = {
            let mut state = self.state();
            state.calls.push("poll");
            state.polls.pop_front().unwrap_or(Poll::Pending)
        };
        match next {
            Poll::Pending => Ok(PollOutcome::Pending),
            Poll::SlowDown(interval) => Ok(PollOutcome::SlowDown { interval }),
            Poll::Grant => Ok(PollOutcome::Granted(self.issue())),
            Poll::Error(err) => Err(GitHubError::DeviceFlow(err)),
            Poll::Offline => Err(Failure::Offline.error()),
        }
    }

    fn refresh(&self, client_id: &str, refresh_token: &str) -> GitHubResult<TokenGrant> {
        assert_eq!(client_id, CLIENT_ID);
        {
            let mut state = self.state();
            state.calls.push("refresh");
            if state.reject_refresh || state.refresh_token.as_deref() != Some(refresh_token) {
                return Err(GitHubError::Reauthorize);
            }
        }
        Ok(self.issue())
    }

    fn login(&self, access_token: &str) -> GitHubResult<String> {
        self.api_call("login", access_token)?;
        Ok(self.login.clone())
    }

    fn repos(&self, access_token: &str) -> GitHubResult<Vec<Repo>> {
        self.api_call("repos", access_token)?;
        Ok(self.repos.clone())
    }

    fn review_queue(&self, access_token: &str) -> GitHubResult<Vec<PullRequest>> {
        self.api_call("review_queue", access_token)?;
        Ok(self.queue.clone())
    }
}

/// Moves the manual clock instead of sleeping, and records each pause.
pub struct ClockSleeper {
    pub clock: Arc<ManualClock>,
    slept: Mutex<Vec<Duration>>,
}

impl ClockSleeper {
    pub fn new(clock: Arc<ManualClock>) -> Arc<Self> {
        Arc::new(Self {
            clock,
            slept: Mutex::default(),
        })
    }

    pub fn slept_secs(&self) -> Vec<u64> {
        self.slept
            .lock()
            .unwrap()
            .iter()
            .map(Duration::as_secs)
            .collect()
    }
}

impl Sleeper for ClockSleeper {
    fn sleep(&self, duration: Duration) {
        self.slept.lock().unwrap().push(duration);
        self.clock.advance(duration.as_millis() as i64);
    }
}
