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

use super::transport::{ChangeKey, PushOutcome, SyncTransport};
use super::{SyncError, SyncResult};
use crate::core::hlc::Hlc;
use crate::core::store::{PushChange, RecordType, RemoteFieldValue};

const PULL_COLUMNS: &str = "record_type,record_id,field,value,rev,server_seq";
const TIMEOUT: Duration = Duration::from_secs(30);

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
            http: Client::builder().timeout(TIMEOUT).build()?,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            access_token: access_token.into(),
        })
    }

    /// Swaps in a refreshed access token.
    pub fn set_access_token(&mut self, access_token: impl Into<String>) {
        self.access_token = access_token.into();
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

/// Turns a non-2xx response into [`SyncError::Http`].
pub(crate) fn check(response: Response) -> SyncResult<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let mut body = response.text().unwrap_or_default();
    body.truncate(500);
    Err(SyncError::Http {
        status: status.as_u16(),
        body,
    })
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
        let response = check(self.authorized(self.http.post(url)).json(&body).send()?)?;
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

    fn pull(&self, cursor: i64, limit: usize) -> SyncResult<Vec<RemoteFieldValue>> {
        let url = format!("{}/rest/v1/field_values", self.base_url);
        let request = self.http.get(url).query(&[
            ("select", PULL_COLUMNS.to_owned()),
            ("server_seq", format!("gt.{cursor}")),
            ("order", "server_seq.asc".to_owned()),
            ("limit", limit.to_string()),
        ]);
        let rows: Vec<WireRow> = check(self.authorized(request).send()?)?.json()?;
        rows.into_iter()
            .map(|row| {
                Ok(RemoteFieldValue {
                    record_type: record_type(&row.record_type)?,
                    record_id: row.record_id,
                    field: row.field,
                    value: row.value,
                    rev: hlc(&row.rev)?,
                    server_seq: row.server_seq,
                })
            })
            .collect()
    }
}
