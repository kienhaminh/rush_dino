use std::time::Duration;

use futures::StreamExt;
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::mpsc;
use uuid::Uuid;

const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";
const MAX_IDEMPOTENT_RETRIES: usize = 2;

fn retry_backoff(attempt: usize) -> Duration {
    #[cfg(test)]
    {
        let _ = attempt;
        Duration::from_millis(1)
    }
    #[cfg(not(test))]
    {
        let ms = match attempt {
            0 => 100,
            _ => 250,
        };
        Duration::from_millis(ms)
    }
}

fn is_mutating_method(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

fn should_retry_idempotent(err: &ApiError) -> bool {
    match err.status_code {
        None => err.retryable,
        Some(502..=504) => true,
        Some(409) => err.code.as_deref() == Some("idempotency_in_progress"),
        _ => false,
    }
}

use crate::client::credential::Credential;
use crate::models::{
    AgentListResponse, AgentSetupPatch, AgentSummary, AvailableModel, ChatSteering,
    ConversationHistory, ConversationListResponse, ConversationRun, ConversationUpdates,
    CreateConversationRequest, HealthResponse, PersistAgentRequest, ProviderProfileSummary,
    RunDetailResponse, SystemCapabilitiesResponse,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStreamDeltaEvent {
    pub run_id: String,
    #[serde(default)]
    pub text_delta: String,
    #[serde(default)]
    pub thinking_delta: String,
    #[serde(default)]
    pub reset: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationSseEvent {
    Changed,
    Delta(LiveStreamDeltaEvent),
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{message}")]
pub struct ApiError {
    pub message: String,
    pub status_code: Option<u16>,
    pub code: Option<String>,
    pub retryable: bool,
}

impl ApiError {
    pub fn new(message: impl Into<String>, status_code: Option<u16>, code: Option<String>) -> Self {
        Self {
            message: message.into(),
            status_code,
            code,
            retryable: false,
        }
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    fn request_failed(error: reqwest::Error) -> Self {
        Self::new(
            format!(
                "HTTP request failed: {}",
                crate::client::tls::error_text(&error)
            ),
            None,
            None,
        )
        .with_retryable(true)
    }

    fn from_http_status(status: u16, body: &[u8]) -> Self {
        let message = Self::parse_error_message(body)
            .unwrap_or_else(|| format!("Server returned HTTP {status}"));
        Self::new(message, Some(status), Self::parse_error_code(body))
    }

    pub fn is_resync_required(&self) -> bool {
        self.status_code == Some(409)
            && self.code.as_deref() == Some("conversation_resync_required")
    }

    /// The server's own sentence from an `{"error": "..."}` body, without the error kind
    /// prefix (`validation error: `) or the body's `code` in front of it
    /// (`connect_code_invalid: `): people read the sentence, programs match on `code`. `None`
    /// for a bare code or an empty or non-JSON body.
    pub fn parse_error_message(body: &[u8]) -> Option<String> {
        const MAX_CHARS: usize = 240;
        let parsed: Value = serde_json::from_slice(body).ok()?;
        let err = ["error", "message"]
            .iter()
            .find_map(|key| parsed.get(*key).and_then(Value::as_str))?
            .trim();
        if !err.contains(' ') {
            return None;
        }
        let err = Self::parse_error_code(body)
            .and_then(|code| err.strip_prefix(code.as_str())?.strip_prefix(':'))
            .map(str::trim_start)
            .unwrap_or(err);
        let message = ["validation error: ", "conflict: ", "not found: "]
            .iter()
            .find_map(|prefix| err.strip_prefix(prefix))
            .unwrap_or(err)
            .trim();
        if message.is_empty() {
            return None;
        }
        if message.chars().count() <= MAX_CHARS {
            return Some(message.to_owned());
        }
        let cut: String = message.chars().take(MAX_CHARS - 1).collect();
        Some(format!("{}…", cut.trim_end()))
    }

    pub(crate) fn parse_error_code(body: &[u8]) -> Option<String> {
        let parsed: Value = serde_json::from_slice(body).ok()?;
        if let Some(code) = parsed
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            return Some(code.to_owned());
        }
        let err = parsed.get("error")?.as_str()?;
        let code = err.split(':').next().unwrap_or(err).trim();
        if code.is_empty() || code.contains(' ') {
            None
        } else {
            Some(code.to_owned())
        }
    }

    pub fn parse_retryable(body: &[u8]) -> bool {
        serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|parsed| parsed.get("retryable").and_then(Value::as_bool))
            .unwrap_or(false)
    }
}

/// Authenticated HTTP + SSE client for the RushDino server.
#[derive(Debug, Clone)]
pub struct ApiClient {
    pub base_url: String,
    credential: Credential,
    client: Client,
    sse_client: Client,
    coordinator: std::sync::Arc<super::local::coordinator::LocalSpaceCoordinator>,
}

fn local_scope_endpoint(base_url: &str, collapse_loopback: bool) -> &str {
    if collapse_loopback && super::profiles::is_loopback_url(base_url) {
        "loopback"
    } else {
        base_url
    }
}

impl ApiClient {
    pub(super) fn local_scope(&self, space: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let endpoint = local_scope_endpoint(&self.base_url, !cfg!(test));
        for field in [endpoint, self.credential.to_stored().as_str(), space] {
            hash.update(field.as_bytes());
            hash.update([0]);
        }
        format!("{:x}", hash.finalize())
    }

    /// A client signing with the operator HMAC secret in hex.
    pub fn new(base_url: impl Into<String>, secret_hex: &str) -> Result<Self, ApiError> {
        let credential =
            Credential::operator_hex(secret_hex).map_err(|e| ApiError::new(e, None, None))?;
        Ok(Self::with_credential(base_url, credential))
    }

    /// A client for `base_url`, held to the certificate pin that address has (`client::tls`).
    pub fn with_credential(base_url: impl Into<String>, credential: Credential) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        let client = crate::client::tls::client_builder(&base_url)
            .timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client construction failed");
        let sse_client = crate::client::tls::client_builder(&base_url)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("reqwest sse client construction failed");
        Self {
            base_url,
            credential,
            client,
            sse_client,
            coordinator: std::sync::Arc::new(
                super::local::coordinator::LocalSpaceCoordinator::new(),
            ),
        }
    }

    pub fn local_coordinator(
        &self,
    ) -> &std::sync::Arc<super::local::coordinator::LocalSpaceCoordinator> {
        &self.coordinator
    }

    pub fn space_events(
        &self,
    ) -> tokio::sync::broadcast::Receiver<super::local::coordinator::SpaceEvent> {
        self.coordinator.subscribe()
    }

    /// Whether requests carry this desktop's own device key (not the operator secret).
    pub fn uses_device_key(&self) -> bool {
        self.credential.is_device()
    }

    /// Signs a request to `path` (with its query string) as it goes out: the server checks the
    /// path and query it receives, so they are signed as the URL encodes them.
    pub fn authorization(&self, method: &str, path: &str, body: &[u8]) -> String {
        let target = reqwest::Url::parse(&format!("{}{path}", self.base_url))
            .map(|url| crate::client::Signer::request_target(&url))
            .unwrap_or_else(|_| path.to_owned());
        self.credential.authorization(method, &target, body)
    }

    pub fn path_segment(value: &str) -> String {
        crate::models::format::path_segment(value)
    }

    /// Sends `bytes` as they are (one piece of an upload) and reads the JSON answer.
    pub async fn put_bytes(&self, path: &str, bytes: Vec<u8>) -> Result<Value, ApiError> {
        let resp = self
            .request_with(
                Method::PUT,
                path,
                Some(bytes),
                "application/octet-stream",
                Some(Duration::from_secs(120)),
                None,
            )
            .await?;
        decode_json(&Method::PUT, path, &resp)
    }

    /// Reads a response as it is (a downloaded file), allowing `timeout` for it.
    pub async fn get_bytes(&self, path: &str, timeout: Duration) -> Result<Vec<u8>, ApiError> {
        self.request_with(
            Method::GET,
            path,
            None,
            "application/json",
            Some(timeout),
            None,
        )
        .await
    }

    async fn request_with(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        content_type: &'static str,
        timeout: Option<Duration>,
        idempotency_key: Option<&str>,
    ) -> Result<Vec<u8>, ApiError> {
        let url = format!("{}{}", self.base_url, path);
        let body_bytes = body.unwrap_or_default();
        let resolved_key = if is_mutating_method(&method) {
            Some(
                idempotency_key
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
            )
        } else {
            None
        };
        let max_attempts = if resolved_key.is_some() {
            1 + MAX_IDEMPOTENT_RETRIES
        } else {
            1
        };

        for attempt in 0..max_attempts {
            // Re-sign every attempt with a fresh HMAC nonce while reusing the same Idempotency-Key.
            let auth = self.authorization(method.as_str(), path, &body_bytes);

            let mut req = self
                .client
                .request(method.clone(), &url)
                .header("Authorization", auth);
            if let Some(key) = resolved_key.as_deref() {
                req = req.header(IDEMPOTENCY_KEY_HEADER, key);
            }
            if let Some(t) = timeout {
                req = req.timeout(t);
            }
            if !body_bytes.is_empty() {
                req = req
                    .header("Content-Type", content_type)
                    .body(body_bytes.clone());
            }

            let err = match req.send().await {
                Ok(response) => {
                    let status = response.status();
                    match response.bytes().await {
                        Ok(data) if status.is_success() => return Ok(data.to_vec()),
                        Ok(data) => ApiError::from_http_status(status.as_u16(), &data)
                            .with_retryable(ApiError::parse_retryable(&data)),
                        Err(e) => {
                            ApiError::new(format!("Failed reading response body: {e}"), None, None)
                                .with_retryable(true)
                        }
                    }
                }
                Err(e) => ApiError::request_failed(e),
            };

            if attempt + 1 < max_attempts && should_retry_idempotent(&err) {
                tokio::time::sleep(retry_backoff(attempt)).await;
                continue;
            }
            return Err(err);
        }

        unreachable!("request_with loop always returns on final attempt")
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        self.send_json(Method::GET, path, None).await
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, ApiError> {
        self.get(path).await
    }

    pub async fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, ApiError> {
        self.send_json(Method::POST, path, body).await
    }

    /// A POST whose answer may take up to `timeout`.
    pub async fn post_json_waiting<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<T, ApiError> {
        self.send_json_with_timeout(Method::POST, path, Some(body), Some(timeout))
            .await
    }

    pub async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, ApiError> {
        self.send_json_with_options(method, path, body, None, None)
            .await
    }

    async fn send_json_with_timeout<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> Result<T, ApiError> {
        self.send_json_with_options(method, path, body, timeout, None)
            .await
    }

    async fn send_json_with_options<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
        idempotency_key: Option<&str>,
    ) -> Result<T, ApiError> {
        let bytes = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| ApiError::new(format!("JSON encode error: {e}"), None, None))?;
        let resp = self
            .request_with(
                method.clone(),
                path,
                bytes,
                "application/json",
                timeout,
                idempotency_key,
            )
            .await?;
        decode_json(&method, path, &resp)
    }

    // --- Health ---

    pub async fn health(&self) -> Result<HealthResponse, ApiError> {
        self.get("/healthz").await
    }

    // --- Conversations & Runs ---

    pub async fn list_conversations(&self) -> Result<ConversationListResponse, ApiError> {
        self.get("/api/conversations").await
    }

    pub async fn create_conversation(
        &self,
        title: Option<&str>,
        source: Option<&str>,
    ) -> Result<crate::models::ConversationSummary, ApiError> {
        let payload = serde_json::to_value(CreateConversationRequest {
            title: title.map(str::to_owned),
            source: source.map(str::to_owned),
        })
        .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/conversations", Some(&payload)).await
    }

    pub async fn conversation_updates(
        &self,
        conversation_id: &str,
        cursor: Option<&str>,
    ) -> Result<ConversationUpdates, ApiError> {
        let seg = Self::path_segment(conversation_id);
        let path = match cursor {
            Some(c) => format!(
                "/api/conversations/{seg}/updates?cursor={}",
                Self::path_segment(c)
            ),
            None => format!("/api/conversations/{seg}/updates"),
        };
        self.get(&path).await
    }

    pub async fn conversation_history(
        &self,
        conversation_id: &str,
        before: &str,
    ) -> Result<ConversationHistory, ApiError> {
        let seg = Self::path_segment(conversation_id);
        let before_seg = Self::path_segment(before);
        self.get(&format!(
            "/api/conversations/{seg}/messages?before={before_seg}"
        ))
        .await
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunDetailResponse, ApiError> {
        self.get(&format!("/api/runs/{}", Self::path_segment(run_id)))
            .await
    }

    pub async fn steer_run(
        &self,
        run_id: &str,
        message: &str,
        request_id: &str,
    ) -> Result<ConversationRun, ApiError> {
        let body = json!({
            "message": message,
            "requestId": request_id,
        });
        self.send_json_with_options(
            Method::POST,
            &format!("/api/runs/{}/steer", Self::path_segment(run_id)),
            Some(&body),
            None,
            Some(request_id),
        )
        .await
    }

    pub async fn submit_chat(
        &self,
        message: &str,
        conversation_id: &str,
        steering: Option<&ChatSteering>,
        skill_names: &[String],
        request_id: &str,
    ) -> Result<ConversationRun, ApiError> {
        if let Some(steer) = steering {
            self.steer_run(&steer.run_id, message, request_id).await
        } else {
            let body = json!({ "message": message, "conversationId": conversation_id, "skillNames": skill_names, "requestId": request_id });
            self.send_json_with_options(
                Method::POST,
                "/api/runs",
                Some(&body),
                None,
                Some(request_id),
            )
            .await
        }
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<Value, ApiError> {
        let path = format!("/api/runs/{}/abort", Self::path_segment(run_id));
        self.send_json(Method::POST, &path, None::<&Value>).await
    }

    pub async fn send_direct_message(
        &self,
        agent_id: &str,
        message: &str,
        request_id: &str,
    ) -> Result<Value, ApiError> {
        let body = json!({"message": message, "requestId": request_id});
        self.send_json_with_options(
            Method::POST,
            &format!("/api/bots/{}/messages", Self::path_segment(agent_id)),
            Some(&body),
            None,
            Some(request_id),
        )
        .await
    }

    /// Streams SSE `event: changed` and `event: delta` notifications from `/api/conversations/:id/events`.
    pub async fn watch_conversation_events(
        &self,
        conversation_id: &str,
        connected_tx: mpsc::UnboundedSender<bool>,
        events_tx: mpsc::UnboundedSender<ConversationSseEvent>,
    ) -> Result<(), ApiError> {
        let path = format!(
            "/api/conversations/{}/events",
            Self::path_segment(conversation_id)
        );
        let url = format!("{}{}", self.base_url, path);
        let auth = self.authorization("GET", &path, &[]);

        let response = self
            .sse_client
            .get(&url)
            .header("Authorization", auth)
            .header("Accept", "text/event-stream")
            .send()
            .await
            .map_err(|e| ApiError::new(format!("SSE connection error: {e}"), None, None))?;

        let status = response.status();
        let is_sse = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|ct| ct.split(';').next())
            .map(str::trim)
            == Some("text/event-stream");

        if !status.is_success() || !is_sse {
            return Err(ApiError::new(
                "Conversation notifications unavailable",
                Some(status.as_u16()),
                None,
            ));
        }

        let _ = connected_tx.send(true);
        let mut stream = response.bytes_stream();
        let mut line = Vec::<u8>::new();
        let mut event = String::new();
        let mut data_buf = String::new();
        let mut has_data = false;
        let mut prev_cr = false;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|e| ApiError::new(format!("SSE stream read error: {e}"), None, None))?;
            for &byte in chunk.as_ref() {
                if byte == b'\n' && prev_cr {
                    prev_cr = false;
                    continue;
                }
                prev_cr = byte == b'\r';
                if byte != b'\n' && byte != b'\r' {
                    line.push(byte);
                    if line.len() > 256 * 1024 {
                        return Err(ApiError::new(
                            "Conversation notification exceeds its limit",
                            None,
                            None,
                        ));
                    }
                    continue;
                }
                let text = String::from_utf8_lossy(&line).into_owned();
                line.clear();
                if text.is_empty() {
                    if has_data {
                        if event == "changed" {
                            let _ = events_tx.send(ConversationSseEvent::Changed);
                        } else if event == "delta"
                            && let Ok(delta) =
                                serde_json::from_str::<LiveStreamDeltaEvent>(&data_buf)
                        {
                            let _ = events_tx.send(ConversationSseEvent::Delta(delta));
                        }
                    }
                    event.clear();
                    data_buf.clear();
                    has_data = false;
                } else if let Some(rest) = text.strip_prefix("event:") {
                    event = rest.strip_prefix(' ').unwrap_or(rest).to_owned();
                } else if let Some(rest) = text.strip_prefix("data:") {
                    if has_data {
                        data_buf.push('\n');
                    }
                    data_buf.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                    has_data = true;
                } else if text == "data" {
                    if has_data {
                        data_buf.push('\n');
                    }
                    has_data = true;
                }
            }
        }

        Ok(())
    }

    // --- Team / Agents ---

    pub async fn list_agents(&self) -> Result<AgentListResponse, ApiError> {
        self.get("/api/bots").await
    }

    /// Model catalog of one provider profile (web `settingsApi.models`).
    pub async fn list_provider_models(
        &self,
        profile_id: &str,
    ) -> Result<Vec<AvailableModel>, ApiError> {
        self.get(&format!(
            "/api/profiles/{}/models",
            Self::path_segment(profile_id)
        ))
        .await
    }

    /// Changes a bot's model or effort without touching the rest of its definition.
    pub async fn update_agent_setup(
        &self,
        patch: &AgentSetupPatch,
    ) -> Result<AgentSummary, ApiError> {
        let mut body = serde_json::Map::new();
        if let Some(profile_id) = &patch.profile_id {
            body.insert("profileId".into(), json!(profile_id));
        }
        if let Some(model) = &patch.model {
            body.insert("model".into(), json!(model));
        }
        if let Some(effort) = &patch.effort {
            body.insert("effort".into(), json!(effort));
        }
        self.send_json(
            Method::PATCH,
            &format!("/api/bots/{}", Self::path_segment(&patch.name)),
            Some(&Value::Object(body)),
        )
        .await
    }

    /// Updates a bot without touching unrelated fields. Main's dedicated route is read-only.
    async fn update_agent_fields(
        &self,
        agent_id: &str,
        fields: Value,
    ) -> Result<AgentSummary, ApiError> {
        let (method, path, body) = agent_update_request(agent_id, fields);
        self.send_json(method, &path, Some(&body)).await
    }

    /// Changes only the procedural avatar of an existing bot.
    pub async fn update_agent_avatar(
        &self,
        agent_id: &str,
        avatar: &Value,
    ) -> Result<AgentSummary, ApiError> {
        self.update_agent_fields(agent_id, json!({ "avatar": avatar }))
            .await
    }

    /// Changes only the bot's instructions, including an empty body to clear them.
    pub async fn update_agent_instructions(
        &self,
        agent_id: &str,
        instructions: &str,
    ) -> Result<AgentSummary, ApiError> {
        self.update_agent_fields(agent_id, json!({ "systemPrompt": instructions }))
            .await
    }

    /// Updates the bot display name, preserving the bot ID and other settings.
    pub async fn update_agent_name(
        &self,
        agent_id: &str,
        display_name: &str,
    ) -> Result<AgentSummary, ApiError> {
        self.update_agent_fields(agent_id, json!({ "displayName": display_name }))
            .await
    }

    pub async fn get_main_agent(&self) -> Result<AgentSummary, ApiError> {
        let mut main: AgentSummary = self.get("/api/bots/main").await?;
        main.is_main = true;
        Ok(main)
    }

    pub async fn rename_main_bot(&self, display_name: &str) -> Result<AgentSummary, ApiError> {
        self.update_agent_name("main", display_name).await
    }

    pub async fn persist_agent(
        &self,
        request: &PersistAgentRequest,
    ) -> Result<AgentSummary, ApiError> {
        let body =
            serde_json::to_value(request).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/bots", Some(&body)).await
    }

    // --- Settings / Providers / Metrics / Usage ---

    /// The machine the server runs on.
    pub async fn get_server_host(&self) -> Result<crate::models::chat::ServerHost, ApiError> {
        let summary: Value = self.get("/api/system/summary").await?;
        serde_json::from_value(summary["host"].clone()).map_err(|e| {
            ApiError::new(
                format!("the server did not say where it runs: {e}"),
                None,
                None,
            )
        })
    }

    pub async fn get_config(&self) -> Result<Value, ApiError> {
        self.get("/api/config").await
    }

    pub async fn get_credentials(&self) -> Result<Value, ApiError> {
        self.get("/api/credentials").await
    }

    pub async fn patch_credentials(&self, patch: Value) -> Result<Value, ApiError> {
        self.send_json(Method::PATCH, "/api/credentials", Some(&patch))
            .await
    }

    pub async fn list_profiles(&self) -> Result<Vec<ProviderProfileSummary>, ApiError> {
        self.get("/api/profiles").await
    }

    pub async fn create_profile(&self, payload: Value) -> Result<Value, ApiError> {
        self.post_json("/api/profiles", Some(&payload)).await
    }

    pub async fn get_capabilities(&self) -> Result<SystemCapabilitiesResponse, ApiError> {
        self.get("/api/system/capabilities").await
    }
}

fn decode_json<T: DeserializeOwned>(
    method: &Method,
    path: &str,
    bytes: &[u8],
) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| {
        ApiError::new(
            format!("JSON decode error on {method} {path}: {e}"),
            None,
            None,
        )
    })
}

#[cfg(test)]
mod request_tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use axum::{Router, http::HeaderMap, http::StatusCode, routing::post};
    use tokio::sync::Mutex;

    use super::*;

    #[test]
    fn http_status_preserves_server_details_and_leaves_retry_policy_to_caller() {
        let body = br#"{"error":"busy: Try again","retryable":true}"#;
        assert_eq!(
            ApiError::from_http_status(503, body),
            ApiError::new("Try again", Some(503), Some("busy".into()))
        );
        assert_eq!(
            ApiError::from_http_status(502, b"Bad Gateway"),
            ApiError::new("Server returned HTTP 502", Some(502), None)
        );
    }

    #[tokio::test]
    async fn mutating_requests_send_idempotency_key_and_retry_transient_failures_with_fresh_hmac() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::<(Option<String>, Option<String>)>::new()));

        let app = Router::new().route(
            "/api/bots/coder/messages",
            post({
                let attempts = Arc::clone(&attempts);
                let seen = Arc::clone(&seen);
                move |headers: HeaderMap| {
                    let attempts = Arc::clone(&attempts);
                    let seen = Arc::clone(&seen);
                    async move {
                        let idx = attempts.fetch_add(1, Ordering::SeqCst);
                        let key = headers
                            .get("idempotency-key")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        seen.lock().await.push((key, auth));
                        match idx {
                            0 => (
                                StatusCode::SERVICE_UNAVAILABLE,
                                axum::Json(json!({ "error": "temporary overload" })),
                            ),
                            1 => (
                                StatusCode::CONFLICT,
                                axum::Json(json!({
                                    "code": "idempotency_in_progress",
                                    "error": "idempotency_in_progress: still running",
                                    "retryable": true,
                                })),
                            ),
                            _ => (StatusCode::OK, axum::Json(json!({ "ok": true }))),
                        }
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let client = ApiClient::new(format!("http://{addr}"), secret).unwrap();
        let res = client
            .send_direct_message("coder", "hello", "req-fixed-123")
            .await
            .unwrap();
        assert_eq!(res["ok"], true);

        let recorded = seen.lock().await.clone();
        assert_eq!(recorded.len(), 3);
        for (key, _) in &recorded {
            assert_eq!(key.as_deref(), Some("req-fixed-123"));
        }
        // Every retry must re-sign with a fresh HMAC nonce so NonceCache does not reject it.
        assert_ne!(recorded[0].1, recorded[1].1);
        assert_ne!(recorded[1].1, recorded[2].1);

        server.abort();
    }

    #[tokio::test]
    async fn mutating_requests_do_not_retry_idempotency_key_conflict() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route(
            "/api/tasks",
            post({
                let attempts = Arc::clone(&attempts);
                move || {
                    let attempts = Arc::clone(&attempts);
                    async move {
                        attempts.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::CONFLICT,
                            axum::Json(json!({
                                "code": "idempotency_key_conflict",
                                "error": "idempotency_key_conflict: payload mismatch",
                                "retryable": false,
                            })),
                        )
                    }
                }
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let client = ApiClient::new(format!("http://{addr}"), secret).unwrap();
        let err = client
            .post_json::<Value>("/api/tasks", Some(&json!({ "title": "a" })))
            .await
            .unwrap_err();
        assert_eq!(err.status_code, Some(409));
        assert_eq!(err.code.as_deref(), Some("idempotency_key_conflict"));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        server.abort();
    }
}

fn agent_update_request(agent_id: &str, fields: Value) -> (Method, String, Value) {
    (
        Method::PATCH,
        format!("/api/bots/{}", ApiClient::path_segment(agent_id)),
        fields,
    )
}

#[cfg(test)]
mod local_scope_tests {
    use super::local_scope_endpoint;

    #[test]
    fn loopback_urls_collapse_when_enabled_and_remote_urls_stay_distinct() {
        assert_eq!(
            local_scope_endpoint("http://127.0.0.1:51371", true),
            "loopback"
        );
        assert_eq!(
            local_scope_endpoint("http://127.0.0.1:57978", true),
            "loopback"
        );
        assert_eq!(
            local_scope_endpoint("http://localhost:28847", true),
            "loopback"
        );
        assert_eq!(
            local_scope_endpoint("https://dino.example.com:8443", true),
            "https://dino.example.com:8443"
        );
        assert_eq!(
            local_scope_endpoint("http://127.0.0.1:51371", false),
            "http://127.0.0.1:51371"
        );
    }
}

#[cfg(test)]
#[path = "api_error_tests.rs"]
mod api_error_tests;
