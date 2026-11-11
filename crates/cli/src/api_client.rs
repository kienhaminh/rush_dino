// crates/cli/src/api_client.rs
use rand::Rng;
use reqwest::{Client, Method};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::Value;

pub struct ApiClient {
    client: Client,
    base_url: String,
    signing_secret: Option<Vec<u8>>,
    /// The caller token of the agent shell this runs in (ADR 0061); it replaces the signature.
    caller_token: Option<String>,
}

impl ApiClient {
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
            caller_token: None,
        })
    }

    pub fn try_new() -> Result<Self> {
        // Inside an agent's shell the server-issued token is the credential: the CLI acts as that
        // agent and never as the operator, so it neither needs nor reads the operator's secret.
        let caller_token = std::env::var(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV)
            .ok()
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty());
        let config = match AppConfig::load() {
            Ok(config) => config,
            // The fence closes config.toml. A caller token still reaches the server that issued
            // it; without the token the closed credentials are what the operator path can report
            // (ADR 0061).
            Err(error) if config_file_unreadable(&error) => {
                return connect_with_closed_config(caller_token, error);
            }
            Err(error) => return Err(error),
        };
        if caller_token.is_some() {
            return Ok(Self {
                caller_token,
                ..Self::unsigned(&config)?
            });
        }
        // The operator always signs (ADR 0063). A home that predates the secret gets one here; the
        // server writes the same file on its first start. Inside an agent's fenced shell the file
        // is closed (ADR 0018, 0061).
        let credential_error = |error| {
            AppError::Validation(format!(
                "cannot read the operator's credentials to sign this request ({error}); inside \
                 an agent's shell, rushdino authenticates with the caller token in {}",
                rushdino_agent::caller_tokens::CALLER_TOKEN_ENV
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

    /// Retry the same idempotent operation when the server connection is interrupted.
    pub async fn post_retry_transport(&self, path: &str, body: Value) -> Result<Value> {
        if self.caller_token.is_none() {
            return self.post(path, body).await;
        }
        let bytes = serde_json::to_vec(&body)
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        loop {
            match self
                .signed(Method::POST, path, Some(bytes.clone()))
                .send()
                .await
            {
                Ok(response) => {
                    let status = response.status();
                    match response.text().await {
                        Ok(text) if status.is_success() => {
                            if text.is_empty() {
                                return Ok(Value::Null);
                            }
                            return serde_json::from_str(&text).map_err(|e| {
                                AppError::Agent(format!("Failed to parse response: {e}"))
                            });
                        }
                        Ok(text) => {
                            return Err(AppError::Agent(format!("Server error {status}: {text}")));
                        }
                        Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
                    }
                }
                Err(error)
                    if error.is_connect()
                        || error.is_timeout()
                        || error.is_request()
                        || error.is_body() =>
                {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                Err(error) => return Err(AppError::Agent(format!("Request failed: {error}"))),
            }
        }
    }

    pub async fn put(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PUT, path, Some(body)).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PATCH, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None).await
    }

    pub async fn delete_with_body(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::DELETE, path, Some(body)).await
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let bytes = body
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        self.request_raw(method, path, bytes).await
    }

    /// Sends `body` as JSON and returns the status and body text whatever the
    /// status; `Err` means nothing usable came back.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, String)> {
        let response = self
            .signed(method, path, body)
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
        if let Some(token) = &self.caller_token {
            request = request.header(rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER, token);
        } else if let Some(secret) = &self.signing_secret {
            let now = rushdino_common::time::unix_secs();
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

/// Host and port issued with a caller token. Both are required: a default port would
/// reach a different server than the one that handed out the token.
fn issued_endpoint(host: Option<&str>, port: Option<&str>) -> Result<(String, u16)> {
    let host = host.map(str::trim).filter(|value| !value.is_empty());
    let port = port.map(str::trim).filter(|value| !value.is_empty());
    let (Some(host), Some(port)) = (host, port) else {
        return Err(AppError::Validation(
            "caller token has no issued server endpoint (RUSHDINO_HOST and RUSHDINO_PORT)".into(),
        ));
    };
    let port = port
        .parse::<u16>()
        .map_err(|_| AppError::Validation(format!("RUSHDINO_PORT is not a port: {port}")))?;
    Ok((host.to_owned(), port))
}

fn config_file_unreadable(error: &AppError) -> bool {
    let AppError::Config(inner) = error else {
        return false;
    };
    permission_denied(&inner.to_string())
}

fn permission_denied(text: &str) -> bool {
    text.contains("Permission denied") || text.contains("os error 13")
}

fn connect_with_closed_config(caller_token: Option<String>, error: AppError) -> Result<ApiClient> {
    if let Some(token) = caller_token {
        let host = std::env::var("RUSHDINO_HOST").ok();
        let port = std::env::var("RUSHDINO_PORT").ok();
        let (host, port) = issued_endpoint(host.as_deref(), port.as_deref())?;
        let config = AppConfig {
            host,
            port,
            ..AppConfig::default()
        };
        return Ok(ApiClient {
            caller_token: Some(token),
            ..ApiClient::unsigned(&config)?
        });
    }
    let credentials = rushdino_common::init::default_home_dir().join("credentials.toml");
    match std::fs::File::open(credentials) {
        Err(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(AppError::Validation(format!(
                "cannot read the operator's credentials to sign this request ({io}); inside \
                 an agent's shell, rushdino authenticates with the caller token in {}",
                rushdino_agent::caller_tokens::CALLER_TOKEN_ENV
            )))
        }
        _ => Err(error),
    }
}

#[cfg(test)]
#[path = "api_client_tests.rs"]
mod tests;
