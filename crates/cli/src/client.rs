//! Authenticated HTTP client and HMAC request signing for the RushDino server API.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use rushdino_common::security::hmac::{canonical_message, compute_hmac};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use serde_json::Value;
use uuid::Uuid;

use crate::constants::{HTTP_TIMEOUT, URL_ENV};

/// Normalizes a server base URL by trimming whitespace and trailing slashes.
pub fn normalize_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::Validation("server URL cannot be empty".into()));
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(AppError::Validation(format!(
            "server URL must start with http:// or https://: {trimmed}"
        )));
    }
    Ok(trimmed.to_owned())
}

/// Computes the `Authorization: HMAC-SHA256 <ts>.<nonce>.<sig>` header value.
pub fn sign_header(
    secret: &[u8],
    now_unix: u64,
    method: &str,
    path_and_query: &str,
    body: &[u8],
) -> String {
    let nonce = Uuid::new_v4().to_string();
    let msg = canonical_message(now_unix, &nonce, method, path_and_query, body);
    let sig = compute_hmac(secret, &msg);
    format!("HMAC-SHA256 {now_unix}.{nonce}.{sig}")
}

/// Thin HTTP client for communicating with a local or remote RushDino server.
pub struct ApiClient {
    base_url: String,
    secret: Option<Vec<u8>>,
    http: Client,
}

impl ApiClient {
    /// Builds a client from an explicit URL override, `RUSHDINO_URL`, or `config.toml`.
    pub fn from_config(url_override: Option<&str>) -> Result<Self> {
        let env_url = std::env::var(URL_ENV)
            .ok()
            .filter(|raw| !raw.trim().is_empty());
        let base_url = match url_override.or(env_url.as_deref()) {
            Some(raw) => normalize_base_url(raw)?,
            None => {
                let config = AppConfig::load()?;
                let host = if config.host == "0.0.0.0" {
                    "127.0.0.1"
                } else {
                    config.host.as_str()
                };
                normalize_base_url(&format!("http://{host}:{}", config.port))?
            }
        };

        let secret = CredentialsConfig::load()?
            .api_secret()
            .map(|raw| {
                hex::decode(raw).map_err(|e| {
                    AppError::Validation(format!("invalid hex api_secret in credentials.toml: {e}"))
                })
            })
            .transpose()?;

        let http = Client::builder()
            .timeout(HTTP_TIMEOUT)
            .build()
            .map_err(|e| AppError::Agent(format!("failed to construct HTTP client: {e}")))?;

        Ok(Self {
            base_url,
            secret,
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Performs an unauthenticated GET request (e.g. `/healthz`).
    pub async fn get_unsigned(&self, path: &str) -> Result<Value> {
        let url = format!("{}{path}", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("request to {url} failed: {e}")))?;
        parse_json_response(resp).await
    }

    /// Performs a signed JSON POST request with the given per-request timeout.
    pub async fn post_json(&self, path: &str, body: &Value, timeout: Duration) -> Result<Value> {
        let secret = self.secret.as_deref().ok_or_else(|| {
            AppError::Validation(
                "missing operator api_secret; run `rushdino init` or set RUSH_DINO_API_SECRET"
                    .into(),
            )
        })?;
        let payload = serde_json::to_vec(body)
            .map_err(|e| AppError::Validation(format!("failed to encode request body: {e}")))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| AppError::Agent(format!("system clock error: {e}")))?
            .as_secs();
        let auth = sign_header(secret, now, "POST", path, &payload);
        let url = format!("{}{path}", self.base_url);

        let resp = self
            .http
            .post(&url)
            .timeout(timeout)
            .header("content-type", "application/json")
            .header("authorization", auth)
            .body(payload)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("request to {url} failed: {e}")))?;
        parse_json_response(resp).await
    }
}

async fn parse_json_response(resp: reqwest::Response) -> Result<Value> {
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| AppError::Agent(format!("failed to read server response: {e}")))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .or_else(|| v.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| text.trim().to_owned());
        return Err(AppError::Agent(format!(
            "server returned HTTP {}: {detail}",
            status.as_u16()
        )));
    }
    serde_json::from_str(&text)
        .map_err(|e| AppError::Agent(format!("invalid JSON from server: {e}")))
}
