//! The GitHub operations [`super::GitHubService`] needs (the port).

use super::GitHubResult;
use super::model::{DeviceCode, PollOutcome, PullRequest, Repo, TokenGrant};

pub trait GitHubApi: Send + Sync {
    /// `POST /login/device/code`: starts a device-flow sign-in.
    fn request_device_code(&self, client_id: &str) -> GitHubResult<DeviceCode>;

    /// `POST /login/oauth/access_token` with the device code. Terminal
    /// errors (expired, denied, disabled, ...) are
    /// [`super::GitHubError::DeviceFlow`].
    fn poll_token(&self, client_id: &str, device_code: &str) -> GitHubResult<PollOutcome>;

    /// Exchanges a refresh token for new tokens (both rotate). A rejected
    /// refresh token is [`super::GitHubError::Reauthorize`].
    fn refresh(&self, client_id: &str, refresh_token: &str) -> GitHubResult<TokenGrant>;

    /// `GET /user`: the login of the token's user.
    fn login(&self, access_token: &str) -> GitHubResult<String>;

    /// Repositories the token can read, most recently updated first.
    fn repos(&self, access_token: &str) -> GitHubResult<Vec<Repo>>;

    /// Open pull requests that request the user's review.
    fn review_queue(&self, access_token: &str) -> GitHubResult<Vec<PullRequest>>;
}
