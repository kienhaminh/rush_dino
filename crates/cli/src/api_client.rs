// crates/cli/src/api_client.rs
use std::time::Duration;

use rand::Rng;
use reqwest::{Client, Method};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac, request_target};
use serde_json::Value;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub struct ApiClient {
    client: Client,
    base_url: String,
    signing_secret: Option<Vec<u8>>,
}

impl ApiClient {
    fn build_http_client() -> Result<Client> {
        Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AppError::Agent("Cannot initialize HTTP client".into()))
    }

    pub(crate) fn base_url_for(config: &AppConfig) -> String {
        // The API port is plain HTTP on this computer; other computers use the remote port.
        let host = match config.host.as_str() {
            "0.0.0.0" => "127.0.0.1",
            "::" => "::1",
            host => host,
        };
        let host = match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
            _ => host.to_owned(),
        };
        format!("http://{host}:{}", config.port)
    }

    pub(crate) fn unsigned(config: &AppConfig) -> Result<Self> {
        Ok(Self {
            client: Self::build_http_client()?,
            base_url: Self::base_url_for(config),
            signing_secret: None,
        })
    }

    pub fn try_new() -> Result<Self> {
        let config = AppConfig::load()?;
        // The operator always signs. A home that predates the secret gets one here; the
        // server writes the same file on its first start.
        let credential_error = |error| {
            AppError::Validation(format!(
                "cannot read the operator's credentials to sign this request ({error})"
            ))
        };
        let credentials = CredentialsConfig::load().map_err(credential_error)?;
        let secret = match credentials.api_secret() {
            Some(secret) => secret.to_owned(),
            None => CredentialsConfig::ensure_api_secret_at(
                &rushdino_common::init::default_home_dir().join("credentials.toml"),
            )
            .map_err(credential_error)?,
        };
        let signing_secret = Some(hex::decode(&secret).unwrap_or_else(|_| secret.into_bytes()));
        Ok(Self {
            signing_secret,
            ..Self::unsigned(&config)?
        })
    }

    #[cfg(test)]
    pub(crate) fn for_url_for_tests(base_url: String) -> Self {
        Self {
            client: Self::build_http_client().expect("test client"),
            base_url,
            signing_secret: None,
        }
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None, None).await
    }

    pub async fn get_with_timeout(&self, path: &str, timeout: Duration) -> Result<Value> {
        self.request(Method::GET, path, None, Some(timeout)).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::POST, path, Some(body), None).await
    }

    pub async fn post_with_timeout(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.request(Method::POST, path, Some(body), Some(timeout))
            .await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PATCH, path, Some(body), None).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None, None).await
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let bytes = body
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        self.request_raw(method, path, bytes, timeout).await
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let response = self
            .signed(method, path, body, timeout)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        self.parse_response(response).await
    }

    /// Opens a GET whose body the caller reads as it arrives, allowing `timeout` for all of
    /// it; a failure status is an error with the server's message.
    pub async fn download(&self, path: &str, timeout: Duration) -> Result<reqwest::Response> {
        let response = self
            .signed(Method::GET, path, None, Some(timeout))
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        if response.status().is_success() {
            return Ok(response);
        }
        Err(self
            .parse_response(response)
            .await
            .err()
            .unwrap_or_else(|| AppError::Agent("Server refused the download".into())))
    }

    /// Sends `body` without failing on non-2xx HTTP status; returns `(status, text)`.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, String)> {
        let response = self
            .signed(method, path, body, None)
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

    fn signed(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.base_url, path);
        let bytes = body.as_deref().unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url);
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if let Some(secret) = &self.signing_secret {
            let now = rushdino_common::time::unix_secs();
            let nonce = format!("{:032x}", rand::rng().random::<u128>());
            // The path and query string as sent (API version 3).
            let target = reqwest::Url::parse(&url)
                .map(|url| request_target(&url))
                .unwrap_or_else(|_| path.to_owned());
            let signature = compute_hmac(
                secret,
                &canonical_message(now, &nonce, method.as_str(), &target, bytes),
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
            if let Some(env) = parse_api_error_envelope(&body) {
                if let Some(code) = env.code {
                    return Err(AppError::Agent(format!(
                        "Server error {status} [{code}, retryable={}]: {}",
                        env.retryable, env.error
                    )));
                }
            }
            Err(AppError::Agent(format!("Server error {status}: {body}")))
        }
    }
}

pub fn parse_api_error_envelope(body: &str) -> Option<rushdino_common::error::ApiErrorEnvelope> {
    serde_json::from_str(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_for_normalizes_wildcard_hosts_and_ipv6() {
        let mut config = AppConfig {
            host: "0.0.0.0".into(),
            port: 28847,
            ..Default::default()
        };
        assert_eq!(ApiClient::base_url_for(&config), "http://127.0.0.1:28847");

        config.host = "::".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://[::1]:28847");

        config.host = "::1".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://[::1]:28847");

        config.host = "localhost".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://localhost:28847");
    }
}
