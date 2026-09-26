// crates/cli/src/api_client.rs
use rand::Rng;
use reqwest::{Client, Method};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TASK_TOKEN_ENV: &str = "RUSHDINO_TASK_TOKEN";
const TASK_TOKEN_HEADER: &str = "x-rushdino-task-token";

pub struct ApiClient {
    client: Client,
    base_url: String,
    signing_secret: Option<Vec<u8>>,
    task_token: Option<String>,
}

impl ApiClient {
    /// Task mode: authenticates with the task credential only and never
    /// reads the operator secret.
    pub fn for_task(token: String) -> Result<Self> {
        let config = AppConfig::load()?;
        Ok(Self {
            task_token: Some(token),
            ..Self::unsigned(&config)?
        })
    }

    fn unsigned(config: &AppConfig) -> Result<Self> {
        let host = match config.host.as_str() {
            "0.0.0.0" => "127.0.0.1",
            "::" => "[::1]",
            host => host,
        };
        let host = match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
            _ => host.to_owned(),
        };
        Ok(Self {
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| AppError::Agent("Cannot initialize HTTP client".into()))?,
            base_url: format!("http://{}:{}", host, config.port),
            signing_secret: None,
            task_token: None,
        })
    }

    pub fn try_new() -> Result<Self> {
        let config = AppConfig::load()?;
        let signing_secret = if config.security.hmac_auth_enabled {
            let credentials = CredentialsConfig::load()?;
            let secret = credentials
                .api_secret
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    AppError::Validation("HMAC is enabled but api_secret is missing".into())
                })?;
            Some(hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec()))
        } else {
            None
        };
        Ok(Self {
            signing_secret,
            ..Self::unsigned(&config)?
        })
    }

    /// True when a server answers on the configured address, whatever the status.
    pub async fn reachable(&self) -> bool {
        self.client
            .get(format!("{}/healthz", self.base_url))
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .is_ok()
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::POST, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None).await
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let bytes = body
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        self.request_raw(method, path, bytes).await
    }

    /// POSTs JSON bytes and returns the status and body text whatever the
    /// status; `Err` means nothing usable came back.
    pub async fn post_raw(&self, path: &str, body: Vec<u8>) -> Result<(u16, String)> {
        let response = self
            .signed(Method::POST, path, Some(body))
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| AppError::Agent(format!("Response lost: {e}")))?;
        Ok((status, text))
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Value> {
        let response = self
            .signed(method, path, body)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        self.parse_response(response).await
    }

    fn signed(&self, method: Method, path: &str, body: Option<Vec<u8>>) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.base_url, path);
        let bytes = body.as_deref().unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url);
        if let Some(token) = &self.task_token {
            request = request.header(TASK_TOKEN_HEADER, token);
        }
        if let Some(secret) = &self.signing_secret {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let nonce = format!("{:032x}", rand::rng().random::<u128>());
            // Match the server's existing path-only canonical contract.
            let signature = compute_hmac(
                secret,
                &canonical_message(
                    now,
                    &nonce,
                    method.as_str(),
                    path.split('?').next().unwrap_or(path),
                    bytes,
                ),
            );
            request = request.header(
                reqwest::header::AUTHORIZATION,
                format!("HMAC-SHA256 {now}.{nonce}.{signature}"),
            );
        }
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        request
    }

    async fn parse_response(&self, res: reqwest::Response) -> Result<Value> {
        if res.status().is_success() {
            if res.status() == reqwest::StatusCode::NO_CONTENT || res.content_length() == Some(0) {
                return Ok(Value::Null);
            }
            res.json::<Value>()
                .await
                .map_err(|e| AppError::Agent(format!("Failed to parse response: {e}")))
        } else {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            Err(AppError::Agent(format!("Server error {status}: {body}")))
        }
    }
}
