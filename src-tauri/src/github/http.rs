//! [`GitHubApi`] over github.com with blocking `reqwest`.
//!
//! Requests and response parsing are split: the `parse_*` and [`check_api`]
//! functions are pure and unit-tested against sample payloads, so no test
//! talks to GitHub.

use std::fmt;
use std::time::Duration;

use reqwest::blocking::{Client, Response};
use reqwest::header::{ACCEPT, HeaderMap, USER_AGENT};
use serde::Deserialize;

use super::api::GitHubApi;
use super::model::{DeviceCode, PollOutcome, PullRequest, Repo, TokenGrant};
use super::{DeviceFlowError, GitHubError, GitHubResult};

pub const WEB_BASE: &str = "https://github.com";
pub const API_BASE: &str = "https://api.github.com";
/// A generic client name: no personal information in requests.
const CLIENT_NAME: &str = "daymark-desktop";
const API_VERSION: &str = "2022-11-28";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
/// Repositories shown, most recently updated first.
pub const REPOS_PATH: &str = "/user/repos?sort=updated&per_page=30";
/// Search needs an explicit `is:issue` or `is:pull-request` qualifier with
/// GitHub App user tokens (otherwise HTTP 422).
pub const REVIEW_QUERY: &str = "is:pull-request is:open review-requested:@me archived:false";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Fail fast when GitHub is unreachable, so offline is detected quickly.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub struct HttpGitHub {
    http: Client,
    web_base: String,
    api_base: String,
}

impl fmt::Debug for HttpGitHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpGitHub")
            .field("web_base", &self.web_base)
            .field("api_base", &self.api_base)
            .finish_non_exhaustive()
    }
}

impl HttpGitHub {
    pub fn new() -> GitHubResult<Self> {
        Self::with_bases(WEB_BASE, API_BASE)
    }

    pub fn with_bases(web_base: &str, api_base: &str) -> GitHubResult<Self> {
        Ok(Self {
            http: Client::builder()
                .timeout(TIMEOUT)
                .connect_timeout(CONNECT_TIMEOUT)
                .build()?,
            web_base: web_base.trim_end_matches('/').to_owned(),
            api_base: api_base.trim_end_matches('/').to_owned(),
        })
    }

    /// Posts a form to github.com's OAuth endpoints (JSON reply).
    fn post_oauth(&self, path: &str, form: &[(&str, &str)]) -> GitHubResult<(u16, String)> {
        let response = self
            .http
            .post(format!("{}{path}", self.web_base))
            .header(ACCEPT, "application/json")
            .header(USER_AGENT, CLIENT_NAME)
            .form(form)
            .send()?;
        let status = response.status().as_u16();
        Ok((status, response.text()?))
    }

    fn get_api(
        &self,
        access_token: &str,
        path: &str,
        query: &[(&str, &str)],
    ) -> GitHubResult<String> {
        let response = self
            .http
            .get(format!("{}{path}", self.api_base))
            .query(query)
            .header(ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", API_VERSION)
            .header(USER_AGENT, CLIENT_NAME)
            .bearer_auth(access_token)
            .send()?;
        read_api(response)
    }
}

fn read_api(response: Response) -> GitHubResult<String> {
    let status = response.status().as_u16();
    let limits = RateLimit::from_headers(response.headers());
    let body = response.text()?;
    check_api(status, limits, body)
}

impl GitHubApi for HttpGitHub {
    fn request_device_code(&self, client_id: &str) -> GitHubResult<DeviceCode> {
        let (status, body) = self.post_oauth("/login/device/code", &[("client_id", client_id)])?;
        parse_device_code(status, &body)
    }

    fn poll_token(&self, client_id: &str, device_code: &str) -> GitHubResult<PollOutcome> {
        let (status, body) = self.post_oauth(
            "/login/oauth/access_token",
            &[
                ("client_id", client_id),
                ("device_code", device_code),
                ("grant_type", DEVICE_GRANT),
            ],
        )?;
        parse_poll(status, &body)
    }

    fn refresh(&self, client_id: &str, refresh_token: &str) -> GitHubResult<TokenGrant> {
        // Device-flow user tokens refresh without the client secret.
        let (status, body) = self.post_oauth(
            "/login/oauth/access_token",
            &[
                ("client_id", client_id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ],
        )?;
        parse_refresh(status, &body)
    }

    fn login(&self, access_token: &str) -> GitHubResult<String> {
        parse_login(&self.get_api(access_token, "/user", &[])?)
    }

    fn repos(&self, access_token: &str) -> GitHubResult<Vec<Repo>> {
        let (path, query) = REPOS_PATH.split_once('?').unwrap_or((REPOS_PATH, ""));
        let pairs: Vec<(&str, &str)> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .collect();
        parse_repos(&self.get_api(access_token, path, &pairs)?)
    }

    fn review_queue(&self, access_token: &str) -> GitHubResult<Vec<PullRequest>> {
        let body = self.get_api(
            access_token,
            "/search/issues",
            &[
                ("q", REVIEW_QUERY),
                ("sort", "updated"),
                ("order", "desc"),
                ("per_page", "30"),
            ],
        )?;
        parse_search(&body)
    }
}

// ----- response handling (pure) -----

/// The rate-limit headers of an API response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateLimit {
    /// `x-ratelimit-remaining`
    pub remaining: Option<u64>,
    /// `retry-after`, in seconds.
    pub retry_after: Option<u64>,
}

impl RateLimit {
    fn from_headers(headers: &HeaderMap) -> Self {
        let number = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse().ok())
        };
        Self {
            remaining: number("x-ratelimit-remaining"),
            retry_after: number("retry-after"),
        }
    }
}

/// Classifies a REST API response: the body on 2xx, otherwise
/// [`GitHubError::Unauthorized`] (401), [`GitHubError::RateLimited`] (429, or
/// 403 when the rate-limit headers say so) or [`GitHubError::Http`].
pub fn check_api(status: u16, limits: RateLimit, body: String) -> GitHubResult<String> {
    if (200..300).contains(&status) {
        return Ok(body);
    }
    let rate_limited = status == 429
        || (status == 403 && (limits.remaining == Some(0) || limits.retry_after.is_some()));
    if rate_limited {
        return Err(GitHubError::RateLimited {
            retry_after_secs: limits.retry_after,
        });
    }
    if status == 401 {
        return Err(GitHubError::Unauthorized);
    }
    Err(http_error(status, &body))
}

fn http_error(status: u16, body: &str) -> GitHubError {
    let mut body = body.to_owned();
    body.truncate(500);
    GitHubError::Http { status, body }
}

fn protocol(err: serde_json::Error) -> GitHubError {
    GitHubError::Protocol(err.to_string())
}

/// The token endpoint's reply: tokens or an `error` code (sent with HTTP 200).
#[derive(Deserialize)]
struct WireToken {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    refresh_token_expires_in: Option<i64>,
    error: Option<String>,
    interval: Option<u64>,
}

impl WireToken {
    fn parse(status: u16, body: &str) -> GitHubResult<Self> {
        match serde_json::from_str::<Self>(body) {
            Ok(wire) => Ok(wire),
            Err(_) if !(200..300).contains(&status) => Err(http_error(status, body)),
            Err(err) => Err(protocol(err)),
        }
    }

    fn grant(self) -> GitHubResult<TokenGrant> {
        Ok(TokenGrant {
            access_token: self
                .access_token
                .ok_or_else(|| GitHubError::Protocol("token reply without a token".into()))?,
            refresh_token: self.refresh_token,
            expires_in: self.expires_in,
            refresh_token_expires_in: self.refresh_token_expires_in,
        })
    }
}

fn device_error(code: &str) -> DeviceFlowError {
    match code {
        "expired_token" | "token_expired" => DeviceFlowError::Expired,
        "access_denied" => DeviceFlowError::Denied,
        "device_flow_disabled" => DeviceFlowError::Disabled,
        other => DeviceFlowError::Other(other.to_owned()),
    }
}

pub fn parse_device_code(status: u16, body: &str) -> GitHubResult<DeviceCode> {
    #[derive(Deserialize)]
    struct Wire {
        device_code: Option<String>,
        user_code: Option<String>,
        verification_uri: Option<String>,
        expires_in: Option<u64>,
        interval: Option<u64>,
        error: Option<String>,
    }
    let wire: Wire = match serde_json::from_str(body) {
        Ok(wire) => wire,
        Err(_) if !(200..300).contains(&status) => return Err(http_error(status, body)),
        Err(err) => return Err(protocol(err)),
    };
    if let Some(code) = wire.error {
        return Err(GitHubError::DeviceFlow(device_error(&code)));
    }
    if !(200..300).contains(&status) {
        return Err(http_error(status, body));
    }
    let missing = |what: &str| GitHubError::Protocol(format!("device code reply without {what}"));
    Ok(DeviceCode {
        device_code: wire.device_code.ok_or_else(|| missing("device_code"))?,
        user_code: wire.user_code.ok_or_else(|| missing("user_code"))?,
        verification_uri: wire
            .verification_uri
            .ok_or_else(|| missing("verification_uri"))?,
        expires_in: wire.expires_in.unwrap_or(900),
        interval: wire.interval.unwrap_or(5),
    })
}

pub fn parse_poll(status: u16, body: &str) -> GitHubResult<PollOutcome> {
    let wire = WireToken::parse(status, body)?;
    match wire.error.as_deref() {
        Some("authorization_pending") => Ok(PollOutcome::Pending),
        Some("slow_down") => Ok(PollOutcome::SlowDown {
            interval: wire.interval,
        }),
        Some(code) => Err(GitHubError::DeviceFlow(device_error(code))),
        None => wire.grant().map(PollOutcome::Granted),
    }
}

pub fn parse_refresh(status: u16, body: &str) -> GitHubResult<TokenGrant> {
    let wire = WireToken::parse(status, body)?;
    match wire.error.as_deref() {
        Some("bad_refresh_token") => Err(GitHubError::Reauthorize),
        Some(code) => Err(http_error(status, code)),
        None => wire.grant(),
    }
}

pub fn parse_login(body: &str) -> GitHubResult<String> {
    #[derive(Deserialize)]
    struct Wire {
        login: String,
    }
    Ok(serde_json::from_str::<Wire>(body).map_err(protocol)?.login)
}

#[derive(Deserialize)]
struct WireOwner {
    login: String,
}

pub fn parse_repos(body: &str) -> GitHubResult<Vec<Repo>> {
    #[derive(Deserialize)]
    struct Wire {
        id: u64,
        name: String,
        full_name: String,
        owner: WireOwner,
        private: bool,
        html_url: String,
        description: Option<String>,
        language: Option<String>,
        updated_at: String,
    }
    let wire: Vec<Wire> = serde_json::from_str(body).map_err(protocol)?;
    Ok(wire
        .into_iter()
        .map(|r| Repo {
            id: r.id,
            full_name: r.full_name,
            name: r.name,
            owner: r.owner.login,
            private: r.private,
            html_url: r.html_url,
            description: r.description,
            language: r.language,
            updated_at: r.updated_at,
        })
        .collect())
}

pub fn parse_search(body: &str) -> GitHubResult<Vec<PullRequest>> {
    #[derive(Deserialize)]
    struct WireItem {
        id: u64,
        number: u64,
        title: String,
        html_url: String,
        user: Option<WireOwner>,
        #[serde(default)]
        draft: Option<bool>,
        repository_url: String,
        updated_at: String,
    }
    #[derive(Deserialize)]
    struct Wire {
        items: Vec<WireItem>,
    }
    let wire: Wire = serde_json::from_str(body).map_err(protocol)?;
    Ok(wire
        .items
        .into_iter()
        .map(|item| PullRequest {
            id: item.id,
            title: item.title,
            // `https://api.github.com/repos/{owner}/{name}`
            repo: item
                .repository_url
                .split_once("/repos/")
                .map_or_else(|| item.repository_url.clone(), |(_, repo)| repo.to_owned()),
            number: item.number,
            author: item.user.map(|u| u.login),
            html_url: item.html_url,
            updated_at: item.updated_at,
            draft: item.draft.unwrap_or(false),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device_error(result: GitHubResult<PollOutcome>) -> DeviceFlowError {
        match result {
            Err(GitHubError::DeviceFlow(err)) => err,
            other => panic!("expected a device-flow error, got {other:?}"),
        }
    }

    #[test]
    fn device_code_reply_parses() {
        let device = parse_device_code(
            200,
            r#"{"device_code":"3584d83530557fdd1f46af8289938c8ef79f9dc5",
                "user_code":"WDJB-MJHT",
                "verification_uri":"https://github.com/login/device",
                "expires_in":900,"interval":5}"#,
        )
        .unwrap();
        assert_eq!(device.user_code, "WDJB-MJHT");
        assert_eq!(device.verification_uri, "https://github.com/login/device");
        assert_eq!(
            device.device_code,
            "3584d83530557fdd1f46af8289938c8ef79f9dc5"
        );
        assert_eq!((device.expires_in, device.interval), (900, 5));
    }

    #[test]
    fn device_code_errors_are_classified() {
        let err = parse_device_code(200, r#"{"error":"device_flow_disabled"}"#).unwrap_err();
        assert!(matches!(
            err,
            GitHubError::DeviceFlow(DeviceFlowError::Disabled)
        ));
        let err = parse_device_code(404, "Not Found").unwrap_err();
        assert!(matches!(err, GitHubError::Http { status: 404, .. }));
    }

    #[test]
    fn poll_pending_and_slow_down() {
        assert_eq!(
            parse_poll(200, r#"{"error":"authorization_pending"}"#).unwrap(),
            PollOutcome::Pending
        );
        assert_eq!(
            parse_poll(200, r#"{"error":"slow_down","interval":10}"#).unwrap(),
            PollOutcome::SlowDown { interval: Some(10) }
        );
        assert_eq!(
            parse_poll(200, r#"{"error":"slow_down"}"#).unwrap(),
            PollOutcome::SlowDown { interval: None }
        );
    }

    #[test]
    fn poll_terminal_errors() {
        let error = |code: &str| device_error(parse_poll(200, &format!(r#"{{"error":"{code}"}}"#)));
        assert_eq!(error("expired_token"), DeviceFlowError::Expired);
        assert_eq!(error("token_expired"), DeviceFlowError::Expired);
        assert_eq!(error("access_denied"), DeviceFlowError::Denied);
        assert_eq!(error("device_flow_disabled"), DeviceFlowError::Disabled);
        for code in [
            "incorrect_client_credentials",
            "incorrect_device_code",
            "unsupported_grant_type",
            "bad_verification_code",
        ] {
            assert_eq!(error(code), DeviceFlowError::Other(code.into()));
        }
    }

    #[test]
    fn poll_success_returns_both_tokens() {
        let outcome = parse_poll(
            200,
            r#"{"access_token":"ghu_access","expires_in":28800,
                "refresh_token":"ghr_refresh","refresh_token_expires_in":15897600,
                "token_type":"bearer","scope":""}"#,
        )
        .unwrap();
        let PollOutcome::Granted(grant) = outcome else {
            panic!("expected tokens, got {outcome:?}");
        };
        assert_eq!(grant.access_token, "ghu_access");
        assert_eq!(grant.refresh_token.as_deref(), Some("ghr_refresh"));
        assert_eq!(grant.expires_in, Some(28_800));
        assert_eq!(grant.refresh_token_expires_in, Some(15_897_600));
    }

    #[test]
    fn poll_without_tokens_or_error_is_a_protocol_error() {
        assert!(matches!(
            parse_poll(200, "{}"),
            Err(GitHubError::Protocol(_))
        ));
        assert!(matches!(
            parse_poll(200, "<html>"),
            Err(GitHubError::Protocol(_))
        ));
    }

    #[test]
    fn refresh_rotates_or_asks_to_reconnect() {
        let grant = parse_refresh(
            200,
            r#"{"access_token":"ghu_new","refresh_token":"ghr_new","expires_in":28800}"#,
        )
        .unwrap();
        assert_eq!(grant.access_token, "ghu_new");
        assert_eq!(grant.refresh_token.as_deref(), Some("ghr_new"));
        assert!(matches!(
            parse_refresh(200, r#"{"error":"bad_refresh_token"}"#),
            Err(GitHubError::Reauthorize)
        ));
        assert!(matches!(
            parse_refresh(200, r#"{"error":"incorrect_client_credentials"}"#),
            Err(GitHubError::Http { .. })
        ));
    }

    #[test]
    fn api_status_classification() {
        let ok = check_api(200, RateLimit::default(), "[]".into()).unwrap();
        assert_eq!(ok, "[]");
        assert!(matches!(
            check_api(401, RateLimit::default(), "{}".into()),
            Err(GitHubError::Unauthorized)
        ));
        let limited = RateLimit {
            remaining: Some(0),
            retry_after: None,
        };
        assert!(matches!(
            check_api(403, limited, "{}".into()),
            Err(GitHubError::RateLimited { .. })
        ));
        let retry = RateLimit {
            remaining: Some(12),
            retry_after: Some(60),
        };
        assert!(matches!(
            check_api(403, retry, "{}".into()),
            Err(GitHubError::RateLimited {
                retry_after_secs: Some(60)
            })
        ));
        assert!(matches!(
            check_api(429, RateLimit::default(), "{}".into()),
            Err(GitHubError::RateLimited { .. })
        ));
        // A 403 that is not about rate limits is a permissions problem.
        let plain = RateLimit {
            remaining: Some(4999),
            retry_after: None,
        };
        assert!(matches!(
            check_api(403, plain, "{}".into()),
            Err(GitHubError::Http { status: 403, .. })
        ));
        let err = check_api(502, RateLimit::default(), "bad gateway".into()).unwrap_err();
        assert!(err.is_transient());
    }

    #[test]
    fn login_parses() {
        assert_eq!(
            parse_login(r#"{"login":"octocat","id":1}"#).unwrap(),
            "octocat"
        );
        assert!(parse_login("{}").is_err());
    }

    #[test]
    fn repos_parse_from_a_github_sample() {
        let repos = parse_repos(
            r#"[{"id":1296269,"name":"Hello-World","full_name":"octocat/Hello-World",
                 "owner":{"login":"octocat","id":1},"private":false,
                 "html_url":"https://github.com/octocat/Hello-World",
                 "description":"This your first repo!","language":null,
                 "updated_at":"2011-01-26T19:14:43Z","pushed_at":"2011-01-26T19:06:43Z"},
                {"id":2,"name":"daymark","full_name":"me/daymark","owner":{"login":"me"},
                 "private":true,"html_url":"https://github.com/me/daymark",
                 "description":null,"language":"Rust","updated_at":"2026-11-18T08:00:00Z"}]"#,
        )
        .unwrap();
        assert_eq!(repos.len(), 2);
        assert_eq!(
            repos[0],
            Repo {
                id: 1_296_269,
                full_name: "octocat/Hello-World".into(),
                name: "Hello-World".into(),
                owner: "octocat".into(),
                private: false,
                html_url: "https://github.com/octocat/Hello-World".into(),
                description: Some("This your first repo!".into()),
                language: None,
                updated_at: "2011-01-26T19:14:43Z".into(),
            }
        );
        assert!(repos[1].private);
        assert_eq!(repos[1].language.as_deref(), Some("Rust"));
        assert!(matches!(
            parse_repos(r#"{"message":"x"}"#),
            Err(GitHubError::Protocol(_))
        ));
    }

    #[test]
    fn search_results_parse_into_pull_requests() {
        let prs = parse_search(
            r#"{"total_count":1,"incomplete_results":false,"items":[
                {"id":1,"number":1347,"title":"Found a bug",
                 "html_url":"https://github.com/octocat/Hello-World/pull/1347",
                 "user":{"login":"octocat"},"state":"open","draft":true,
                 "repository_url":"https://api.github.com/repos/octocat/Hello-World",
                 "updated_at":"2026-11-17T10:00:00Z",
                 "pull_request":{"html_url":"https://github.com/octocat/Hello-World/pull/1347"}},
                {"id":2,"number":7,"title":"No author",
                 "html_url":"https://github.com/me/daymark/pull/7","user":null,
                 "repository_url":"https://api.github.com/repos/me/daymark",
                 "updated_at":"2026-11-16T10:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(
            prs[0],
            PullRequest {
                id: 1,
                title: "Found a bug".into(),
                repo: "octocat/Hello-World".into(),
                number: 1347,
                author: Some("octocat".into()),
                html_url: "https://github.com/octocat/Hello-World/pull/1347".into(),
                updated_at: "2026-11-17T10:00:00Z".into(),
                draft: true,
            }
        );
        assert_eq!(prs[1].author, None);
        assert!(!prs[1].draft);
        assert_eq!(prs[1].repo, "me/daymark");
    }

    #[test]
    fn the_review_query_names_pull_requests_explicitly() {
        assert!(REVIEW_QUERY.contains("is:pull-request"));
        assert!(REVIEW_QUERY.contains("review-requested:@me"));
        assert!(REVIEW_QUERY.contains("archived:false"));
    }
}
