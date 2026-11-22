//! [`SyncTransport`] over the Supabase Data API (PostgREST).
//!
//! Push calls the `public.push_changes` RPC; pull reads `public.field_values`
//! ordered by `server_seq`. Row Level Security scopes both to the signed-in
//! user, so the access token decides whose data is synced.

use std::fmt;
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use uuid::Uuid;

use super::transport::{ChangeKey, PulledBatch, PushOutcome, SyncTransport};
use super::{SyncError, SyncResult};
use crate::core::hlc::Hlc;
use crate::core::store::{PushChange, RecordType, RemoteFieldValue};

const PULL_COLUMNS: &str = "record_type,record_id,field,value,rev,server_seq";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Fail fast when the server is unreachable, so offline is detected quickly.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) fn http_client() -> SyncResult<Client> {
    Ok(Client::builder()
        .timeout(TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .build()?)
}

pub struct SupabaseTransport {
    http: Client,
    base_url: String,
    api_key: String,
    access_token: String,
}

impl fmt::Debug for SupabaseTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SupabaseTransport")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl SupabaseTransport {
    /// `base_url` is the project URL (e.g. `http://127.0.0.1:54321`),
    /// `api_key` the anon/publishable key, `access_token` the user's JWT.
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        access_token: impl Into<String>,
    ) -> SyncResult<Self> {
        Ok(Self {
            http: http_client()?,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            access_token: access_token.into(),
        })
    }

    /// Swaps in a refreshed access token.
    pub fn set_access_token(&mut self, access_token: impl Into<String>) {
        self.access_token = access_token.into();
    }

    /// A transport without a token yet; [`super::AuthedTransport`] sets one
    /// before every call.
    pub fn unauthenticated(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> SyncResult<Self> {
        Self::new(base_url, api_key, String::new())
    }

    fn authorized(&self, request: RequestBuilder) -> RequestBuilder {
        request
            .header("apikey", &self.api_key)
            .bearer_auth(&self.access_token)
    }
}

#[derive(Serialize)]
struct WireChange<'a> {
    record_type: &'static str,
    record_id: Uuid,
    field: &'a str,
    value: &'a Json,
    rev: String,
    base_rev: Option<String>,
}

#[derive(Serialize)]
struct WirePush<'a> {
    changes: Vec<WireChange<'a>>,
}

#[derive(Deserialize)]
struct WireKey {
    record_type: String,
    record_id: Uuid,
    field: String,
    rev: String,
}

#[derive(Deserialize)]
struct WireOutcome {
    accepted: Vec<WireKey>,
    rejected: Vec<WireKey>,
}

#[derive(Deserialize)]
struct WireRow {
    record_type: String,
    record_id: Uuid,
    field: String,
    value: Json,
    rev: String,
    server_seq: i64,
}

fn record_type(s: &str) -> SyncResult<RecordType> {
    RecordType::parse(s).ok_or_else(|| SyncError::Protocol(format!("unknown record type {s:?}")))
}

fn hlc(s: &str) -> SyncResult<Hlc> {
    s.parse()
        .map_err(|_| SyncError::Protocol(format!("invalid revision {s:?}")))
}

fn key(wire: WireKey) -> SyncResult<ChangeKey> {
    Ok(ChangeKey {
        record_type: record_type(&wire.record_type)?,
        record_id: wire.record_id,
        field: wire.field,
        rev: hlc(&wire.rev)?,
    })
}

/// Which side of the API a response came from: the Auth API reports bad
/// credentials as 400/422, the Data API only uses 401/403 for auth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Api {
    Auth,
    Data,
}

/// Turns a non-2xx response into a classified [`SyncError`]:
/// 5xx and 429 are [`SyncError::Server`], rejected credentials or tokens are
/// [`SyncError::Auth`], anything else is [`SyncError::Http`].
pub(crate) fn check(response: Response, api: Api) -> SyncResult<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().unwrap_or_default();
    Err(classify(status.as_u16(), &body, api))
}

pub(crate) fn classify(status: u16, body: &str, api: Api) -> SyncError {
    let mut body = body.to_owned();
    body.truncate(500);
    let is_auth = match api {
        Api::Data => matches!(status, 401 | 403),
        Api::Auth => (400..500).contains(&status) && status != 429,
    };
    if status >= 500 || status == 429 {
        SyncError::Server { status, body }
    } else if is_auth {
        let (code, message) = error_details(&body);
        SyncError::Auth {
            status,
            code,
            message,
        }
    } else {
        SyncError::Http { status, body }
    }
}

/// Extracts `(error_code, message)` from a Supabase error body. Auth uses
/// `{error_code, msg}` (older versions `{error, error_description}`), the
/// Data API `{code, message}`.
fn error_details(body: &str) -> (Option<String>, String) {
    let json: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    let text = |key: &str| json.get(key).and_then(Json::as_str).map(str::to_owned);
    let code = text("error_code")
        .or_else(|| text("error"))
        .or_else(|| text("code"));
    let message = text("msg")
        .or_else(|| text("error_description"))
        .or_else(|| text("message"))
        .unwrap_or_else(|| body.to_owned());
    (code, message)
}

impl SyncTransport for SupabaseTransport {
    fn push(&self, changes: &[PushChange]) -> SyncResult<PushOutcome> {
        let body = WirePush {
            changes: changes
                .iter()
                .map(|c| WireChange {
                    record_type: c.record_type.as_str(),
                    record_id: c.record_id,
                    field: &c.field,
                    value: &c.value,
                    rev: c.rev.to_sortable_string(),
                    base_rev: c.base_rev.as_ref().map(Hlc::to_sortable_string),
                })
                .collect(),
        };
        let url = format!("{}/rest/v1/rpc/push_changes", self.base_url);
        let response = check(
            self.authorized(self.http.post(url)).json(&body).send()?,
            Api::Data,
        )?;
        let outcome: WireOutcome = response.json()?;
        Ok(PushOutcome {
            accepted: outcome
                .accepted
                .into_iter()
                .map(key)
                .collect::<SyncResult<_>>()?,
            rejected: outcome
                .rejected
                .into_iter()
                .map(key)
                .collect::<SyncResult<_>>()?,
        })
    }

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<PulledBatch> {
        let url = format!("{}/rest/v1/field_values", self.base_url);
        let request = self.http.get(url).query(&[
            ("select", PULL_COLUMNS.to_owned()),
            ("server_seq", format!("gt.{cursor}")),
            ("order", "server_seq.asc".to_owned()),
            ("limit", limit.to_string()),
        ]);
        let rows: Vec<WireRow> = check(self.authorized(request).send()?, Api::Data)?.json()?;
        into_batch(rows)
    }
}

/// Keeps the rows of known record types; the rest are skipped (a newer
/// client may sync types this build does not know) but still advance
/// `max_seq`.
fn into_batch(rows: Vec<WireRow>) -> SyncResult<PulledBatch> {
    let mut batch = PulledBatch {
        raw_count: rows.len(),
        ..PulledBatch::default()
    };
    for row in rows {
        batch.max_seq = batch.max_seq.max(Some(row.server_seq));
        let Some(record_type) = RecordType::parse(&row.record_type) else {
            eprintln!("skipping unknown record type {:?}", row.record_type);
            continue;
        };
        batch.values.push(RemoteFieldValue {
            record_type,
            record_id: row.record_id,
            field: row.field,
            value: row.value,
            rev: hlc(&row.rev)?,
            server_seq: row.server_seq,
        });
    }
    Ok(batch)
}

impl super::TokenTransport for SupabaseTransport {
    fn set_access_token(&mut self, access_token: &str) {
        SupabaseTransport::set_access_token(self, access_token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_record_type_rows_are_skipped() {
        let row = |record_type: &str, seq: i64| WireRow {
            record_type: record_type.into(),
            record_id: Uuid::nil(),
            field: "title".into(),
            value: Json::Null,
            rev: Hlc {
                wall_ms: 1,
                counter: 0,
                node: "n".into(),
            }
            .to_sortable_string(),
            server_seq: seq,
        };

        let batch = into_batch(vec![row("item", 5), row("widget", 6)]).unwrap();

        assert_eq!(batch.values.len(), 1);
        assert_eq!(batch.max_seq, Some(6));
    }

    #[test]
    fn auth_api_errors_are_classified() {
        let wrong_password = classify(
            400,
            r#"{"code":400,"error_code":"invalid_credentials","msg":"Invalid login credentials"}"#,
            Api::Auth,
        );
        assert!(matches!(
            &wrong_password,
            SyncError::Auth { status: 400, code: Some(code), message }
                if code == "invalid_credentials" && message == "Invalid login credentials"
        ));
        let legacy = classify(
            400,
            r#"{"error":"invalid_grant","error_description":"Invalid Refresh Token"}"#,
            Api::Auth,
        );
        assert_eq!(legacy.auth_code(), Some("invalid_grant"));
        assert!(matches!(
            classify(429, "slow down", Api::Auth),
            SyncError::Server { status: 429, .. }
        ));
        assert!(matches!(
            classify(503, "", Api::Auth),
            SyncError::Server { status: 503, .. }
        ));
    }

    #[test]
    fn data_api_errors_are_classified() {
        let expired = classify(
            401,
            r#"{"code":"PGRST301","message":"JWT expired"}"#,
            Api::Data,
        );
        assert!(expired.is_unauthorized());
        assert!(matches!(
            classify(400, "bad filter", Api::Data),
            SyncError::Http { status: 400, .. }
        ));
        assert!(matches!(
            classify(500, "boom", Api::Data),
            SyncError::Server { status: 500, .. }
        ));
    }

    #[test]
    fn unreachable_server_is_a_network_error() {
        // Port 9 (discard) on localhost: nothing listens there.
        let transport = SupabaseTransport::new("http://127.0.0.1:9", "key", "token").unwrap();
        let err = transport.pull(0, 1).unwrap_err();
        assert!(err.is_network(), "{err:?}");
    }
}
