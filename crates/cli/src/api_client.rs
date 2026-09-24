// crates/cli/src/api_client.rs
use rand::Rng;
use reqwest::{Client, Method};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub struct ApiClient {
    client: Client,
    base_url: String,
    signing_secret: Option<Vec<u8>>,
}

impl ApiClient {
    pub fn try_new() -> Result<Self> {
        let config = AppConfig::load()?;
        let host = match config.host.as_str() {
            "0.0.0.0" => "127.0.0.1",
            "::" => "[::1]",
            host => host,
        };
        let host = match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
            _ => host.to_owned(),
        };
        let base_url = format!("http://{}:{}", host, config.port);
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
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| AppError::Agent("Cannot initialize HTTP client".into()))?,
            base_url,
            signing_secret,
        })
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

    pub async fn pilot_get(&self, path: &str) -> Result<Value> {
        self.require_pilot_hmac()?;
        tokio::time::timeout(Duration::from_secs(30), self.get(path))
            .await
            .map_err(|_| AppError::Agent("Pilot inspection timed out".into()))?
    }

    /// Send a retained pilot envelope byte-for-byte, with a fresh HMAC nonce.
    pub async fn pilot_post_bytes(&self, path: &str, bytes: &[u8]) -> Result<Value> {
        self.require_pilot_hmac()?;
        tokio::time::timeout(
            Duration::from_secs(30),
            self.request_raw(Method::POST, path, Some(bytes.to_vec())),
        )
        .await
        .map_err(|_| {
            AppError::Agent("Pilot submission timed out; the server may have accepted it".into())
        })?
    }

    fn require_pilot_hmac(&self) -> Result<()> {
        if self.signing_secret.is_none() {
            return Err(AppError::Validation(
                "Pilot API requests require global HMAC and a configured api_secret".into(),
            ));
        }
        Ok(())
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let bytes = body
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        self.request_raw(method, path, bytes).await
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Value> {
        let url = format!("{}{}", self.base_url, path);
        let bytes = body.as_deref().unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url);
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
        let response = request
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        self.parse_response(response).await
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
