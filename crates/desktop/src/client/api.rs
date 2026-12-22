use std::fmt::Write as _;
use std::time::Duration;

use futures::StreamExt;
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::mpsc;

use crate::client::credential::Credential;
use crate::models::{
    AgentListResponse, AgentSetupPatch, AgentSummary, AttentionResponse, AvailableModel, BotTask,
    BotTaskListResponse, BotTaskNote, BotTaskNotesResponse, BotTelegramStatus, ChatSteering,
    CliProviderStatus, ConversationHistory, ConversationListResponse, ConversationRun,
    ConversationUpdates, CreateConversationRequest, DictationCapabilities, HealthResponse,
    InputRequestDecision, InputRequestResponse, InputRequestStatus, PersistAgentRequest,
    ProviderProfileSummary, RunDetailResponse, SubscriptionMetrics, SystemCapabilitiesResponse,
    TeamActivityPage, UpdateBotTaskPatch, UpdateMode, UpdateStatusSnapshot,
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
    coordinator: std::sync::Arc<super::local_coordinator::LocalSpaceCoordinator>,
}

impl ApiClient {
    pub(super) fn local_scope(&self, space: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for field in [&self.base_url, &self.credential.to_stored(), space] {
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
            coordinator: std::sync::Arc::new(super::local_coordinator::LocalSpaceCoordinator::new()),
        }
    }

    pub fn local_coordinator(
        &self,
    ) -> &std::sync::Arc<super::local_coordinator::LocalSpaceCoordinator> {
        &self.coordinator
    }

    pub fn space_events(
        &self,
    ) -> tokio::sync::broadcast::Receiver<super::local_coordinator::SpaceEvent> {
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
        let mut out = String::with_capacity(value.len());
        for byte in value.as_bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                out.push(*byte as char);
            } else {
                let _ = write!(out, "%{byte:02X}");
            }
        }
        out
    }

    async fn request_bytes(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> Result<Vec<u8>, ApiError> {
        self.request_with(method, path, body, "application/json", timeout)
            .await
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
            )
            .await?;
        serde_json::from_slice(&resp)
            .map_err(|e| ApiError::new(format!("JSON decode error on PUT {path}: {e}"), None, None))
    }

    /// Reads a response as it is (a downloaded file), allowing `timeout` for it.
    pub async fn get_bytes(&self, path: &str, timeout: Duration) -> Result<Vec<u8>, ApiError> {
        self.request_with(Method::GET, path, None, "application/json", Some(timeout))
            .await
    }

    /// Opens an authenticated download without buffering its response body.
    pub(super) async fn download_response(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<reqwest::Response, ApiError> {
        let url = format!("{}{}", self.base_url, path);
        let auth = self.authorization(Method::GET.as_str(), path, &[]);
        let mut request = self.client.get(&url).header("Authorization", auth);
        // Older servers may otherwise gzip encrypted downloads.
        if path.starts_with("/api/state/exports/") {
            request = request.header(reqwest::header::ACCEPT_ENCODING, "identity");
        }
        let response = request.timeout(timeout).send().await.map_err(|e| {
            ApiError::new(
                format!(
                    "HTTP request failed: {}",
                    crate::client::tls::error_text(&e)
                ),
                None,
                None,
            )
            .with_retryable(true)
        })?;
        let status = response.status();
        if !status.is_success() {
            let data = response.bytes().await.unwrap_or_default();
            let message = ApiError::parse_error_message(&data)
                .unwrap_or_else(|| format!("Server returned HTTP {}", status.as_u16()));
            return Err(ApiError::new(
                message,
                Some(status.as_u16()),
                ApiError::parse_error_code(&data),
            ));
        }
        Ok(response)
    }

    /// Streams a GET response into the new file `dest` (owner-only on Unix), calling `progress`
    /// with the bytes written so far, and returns how many were written. Allows `timeout` for
    /// the whole download.
    pub async fn download_to_file(
        &self,
        path: &str,
        dest: &std::path::Path,
        timeout: Duration,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<u64, ApiError> {
        let response = self.download_response(path, timeout).await?;
        save_response(response, dest, progress).await
    }

    /// Saves the chats `GET /api/sessions/export` sends for `query` (its `?…` part, or empty)
    /// as JSON Lines at `dest`, replacing a file the person chose to replace, and returns how
    /// many chats it holds. With none, nothing is written. A failed or cut-off download leaves
    /// `dest` as it was.
    pub async fn export_chats(
        &self,
        query: &str,
        dest: &std::path::Path,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<u64, ApiError> {
        const EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
        let response = self
            .download_response(&format!("/api/sessions/export{query}"), EXPORT_TIMEOUT)
            .await?;
        let chats = response
            .headers()
            .get("x-rushdino-chats")
            .and_then(|value| value.to_str().ok()?.parse().ok())
            .unwrap_or_default();
        if chats == 0 {
            return Ok(0);
        }
        let mut part = dest.as_os_str().to_owned();
        part.push(".part");
        let part = std::path::PathBuf::from(part);
        let _ = tokio::fs::remove_file(&part).await;
        if let Err(error) = save_response(response, &part, progress).await {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(error);
        }
        tokio::fs::rename(&part, dest)
            .await
            .map_err(|e| ApiError::new(format!("{}: {e}", dest.display()), None, None))?;
        Ok(chats)
    }

    async fn request_with(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        content_type: &'static str,
        timeout: Option<Duration>,
    ) -> Result<Vec<u8>, ApiError> {
        let url = format!("{}{}", self.base_url, path);
        let body_bytes = body.unwrap_or_default();
        let has_body =
            !body_bytes.is_empty() || matches!(method, Method::POST | Method::PUT | Method::PATCH);
        let auth = self.authorization(method.as_str(), path, &body_bytes);

        let mut req = self
            .client
            .request(method, &url)
            .header("Authorization", auth);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        if has_body && !body_bytes.is_empty() {
            req = req.header("Content-Type", content_type).body(body_bytes);
        }

        let response = req.send().await.map_err(|e| {
            ApiError::new(
                format!(
                    "HTTP request failed: {}",
                    crate::client::tls::error_text(&e)
                ),
                None,
                None,
            )
            .with_retryable(true)
        })?;
        let status = response.status();
        let data = response.bytes().await.map_err(|e| {
            ApiError::new(format!("Failed reading response body: {e}"), None, None)
                .with_retryable(true)
        })?;

        if !status.is_success() {
            let retryable = ApiError::parse_retryable(&data);
            let code = ApiError::parse_error_code(&data);
            let message = ApiError::parse_error_message(&data)
                .unwrap_or_else(|| format!("Server returned HTTP {}", status.as_u16()));
            return Err(
                ApiError::new(message, Some(status.as_u16()), code).with_retryable(retryable)
            );
        }

        Ok(data.to_vec())
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let bytes = self.request_bytes(Method::GET, path, None, None).await?;
        serde_json::from_slice(&bytes)
            .map_err(|e| ApiError::new(format!("JSON decode error on GET {path}: {e}"), None, None))
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, ApiError> {
        self.get(path).await
    }

    pub async fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, ApiError> {
        let bytes = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| ApiError::new(format!("JSON encode error: {e}"), None, None))?;
        let resp = self.request_bytes(Method::POST, path, bytes, None).await?;
        serde_json::from_slice(&resp).map_err(|e| {
            ApiError::new(format!("JSON decode error on POST {path}: {e}"), None, None)
        })
    }

    /// A POST whose answer may take up to `timeout`.
    pub async fn post_json_waiting<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<T, ApiError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|e| ApiError::new(format!("JSON encode error: {e}"), None, None))?;
        let resp = self
            .request_bytes(Method::POST, path, Some(bytes), Some(timeout))
            .await?;
        serde_json::from_slice(&resp).map_err(|e| {
            ApiError::new(format!("JSON decode error on POST {path}: {e}"), None, None)
        })
    }

    pub async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, ApiError> {
        let bytes = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| ApiError::new(format!("JSON encode error: {e}"), None, None))?;
        let resp = self
            .request_bytes(method.clone(), path, bytes, None)
            .await?;
        serde_json::from_slice(&resp).map_err(|e| {
            ApiError::new(
                format!("JSON decode error on {} {path}: {e}", method.as_str()),
                None,
                None,
            )
        })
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

    pub async fn create_run(
        &self,
        message: &str,
        conversation_id: &str,
        skill_names: &[String],
    ) -> Result<ConversationRun, ApiError> {
        let body = json!({
            "message": message,
            "conversationId": conversation_id,
            "skillNames": skill_names,
        });
        self.post_json("/api/runs", Some(&body)).await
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
        self.post_json(
            &format!("/api/runs/{}/steer", Self::path_segment(run_id)),
            Some(&body),
        )
        .await
    }

    pub async fn submit_chat(
        &self,
        message: &str,
        conversation_id: &str,
        steering: Option<&ChatSteering>,
    ) -> Result<ConversationRun, ApiError> {
        if let Some(steer) = steering {
            self.steer_run(&steer.run_id, message, &steer.request_id)
                .await
        } else {
            self.create_run(message, conversation_id, &[]).await
        }
    }

    pub async fn submit_chat_with_id(
        &self,
        message: &str,
        conversation_id: &str,
        steering: Option<&ChatSteering>,
        request_id: &str,
    ) -> Result<ConversationRun, ApiError> {
        if let Some(steer) = steering {
            self.steer_run(&steer.run_id, message, request_id).await
        } else {
            self.post_json("/api/runs", Some(&json!({ "message": message, "conversationId": conversation_id, "skillNames": [], "requestId": request_id }))).await
        }
    }

    pub async fn assign_agent_work_with_id(
        &self,
        agent_id: &str,
        message: &str,
        request_id: &str,
    ) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/agents/{}/assign", Self::path_segment(agent_id)),
            Some(&json!({"message": message, "requestId": request_id})),
        )
        .await
    }

    // --- InputRequests ---

    /// The questions, approvals and paused runs waiting for the user, across every chat.
    pub async fn list_input_requests(&self) -> Result<Vec<crate::models::InputRequest>, ApiError> {
        #[derive(serde::Deserialize)]
        struct Pending {
            items: Vec<crate::models::InputRequest>,
        }
        Ok(self.get::<Pending>("/api/input-requests").await?.items)
    }

    pub async fn resolve_input_request(
        &self,
        request_id: &str,
        decision: &InputRequestDecision,
    ) -> Result<InputRequestResponse, ApiError> {
        let body =
            serde_json::to_value(decision).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json(
            &format!("/api/input-requests/{}", Self::path_segment(request_id)),
            Some(&body),
        )
        .await
    }

    pub async fn answer_chat_input(
        &self,
        request_id: &str,
        values: Option<Value>,
    ) -> Result<InputRequestResponse, ApiError> {
        let status = if values.is_some() {
            InputRequestStatus::Submitted
        } else {
            InputRequestStatus::Cancelled
        };
        let decision = InputRequestDecision { status, values };
        self.resolve_input_request(request_id, &decision).await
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
        self.get("/api/agents").await
    }

    pub async fn task_retention(&self) -> Result<crate::models::TaskRetentionPolicy, ApiError> {
        self.get("/api/tasks/retention").await
    }

    pub async fn update_task_retention(
        &self,
        policy: crate::models::TaskRetentionPolicy,
    ) -> Result<crate::models::TaskRetentionPolicy, ApiError> {
        self.send_json(Method::PUT, "/api/tasks/retention", Some(&json!(policy)))
            .await
    }

    pub async fn keep_task(&self, id: &str, keep: bool) -> Result<Value, ApiError> {
        self.send_json(
            Method::PUT,
            &format!("/api/tasks/{}/keep", Self::path_segment(id)),
            Some(&json!({"keep":keep})),
        )
        .await
    }

    pub async fn link_evidence(&self, id: &str, url: &str) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/tasks/{}/evidence", Self::path_segment(id)),
            Some(&json!({"url":url})),
        )
        .await
    }

    pub async fn list_tasks(&self) -> Result<BotTaskListResponse, ApiError> {
        self.get("/api/tasks").await
    }

    /// The status of every GitHub pull request linked to a task, as the server last saw it.
    pub async fn task_pull_requests(&self) -> Result<crate::models::TrackedPulls, ApiError> {
        self.get("/api/tasks/pull-requests").await
    }

    pub async fn delete_completed_task(&self, id: &str) -> Result<(), ApiError> {
        let path = format!("/api/tasks/{}/completed", Self::path_segment(id));
        self.send_json::<Value>(Method::DELETE, &path, None).await?;
        Ok(())
    }

    pub async fn list_task_notes(&self, id: &str) -> Result<BotTaskNotesResponse, ApiError> {
        let path = format!("/api/tasks/{}/notes", Self::path_segment(id));
        self.get(&path).await
    }

    pub async fn add_task_note(
        &self,
        id: &str,
        body: &str,
        reply_to_note_id: Option<&str>,
    ) -> Result<BotTaskNote, ApiError> {
        let path = format!("/api/tasks/{}/notes", Self::path_segment(id));
        let mut payload = json!({ "body": body });
        if let Some(reply_id) = reply_to_note_id.filter(|s| !s.trim().is_empty()) {
            payload["replyToNoteId"] = json!(reply_id);
        }
        self.send_json(Method::POST, &path, Some(&payload)).await
    }

    pub async fn update_task(
        &self,
        id: &str,
        patch: &UpdateBotTaskPatch,
    ) -> Result<BotTask, ApiError> {
        let path = format!("/api/tasks/{}", Self::path_segment(id));
        let payload = serde_json::to_value(patch)
            .map_err(|err| ApiError::new(err.to_string(), None, None))?;
        self.send_json(Method::PATCH, &path, Some(&payload)).await
    }

    pub async fn dispatch_task(&self, id: &str) -> Result<Value, ApiError> {
        let path = format!("/api/tasks/{}/dispatch", Self::path_segment(id));
        self.send_json(Method::POST, &path, Some(&json!({}))).await
    }

    pub async fn get_attention(&self) -> Result<AttentionResponse, ApiError> {
        self.get("/api/attention").await
    }

    pub async fn get_agent_telegram(&self, agent_id: &str) -> Result<BotTelegramStatus, ApiError> {
        self.get(&Self::telegram_path(agent_id, "")).await
    }

    /// `PUT /api/agents/:id/telegram` with a new token or an empty body object to reuse the server’s token.
    pub async fn connect_agent_telegram<T: serde::de::DeserializeOwned>(
        &self,
        agent_id: &str,
        bot_token: Option<&str>,
    ) -> Result<T, ApiError> {
        let body = match bot_token {
            Some(token) => serde_json::json!({ "botToken": token }),
            None => serde_json::json!({}),
        };
        self.send_json(Method::PUT, &Self::telegram_path(agent_id, ""), Some(&body))
            .await
    }

    /// `POST /api/agents/:id/telegram/pair`: a new one-time pairing code.
    pub async fn pair_agent_telegram<T: serde::de::DeserializeOwned>(
        &self,
        agent_id: &str,
    ) -> Result<T, ApiError> {
        self.send_json(Method::POST, &Self::telegram_path(agent_id, "/pair"), None)
            .await
    }

    /// `DELETE /api/agents/:id/telegram`: removes the token and the pairing.
    pub async fn disconnect_agent_telegram<T: serde::de::DeserializeOwned>(
        &self,
        agent_id: &str,
    ) -> Result<T, ApiError> {
        self.send_json(Method::DELETE, &Self::telegram_path(agent_id, ""), None)
            .await
    }

    pub fn telegram_path(agent_id: &str, suffix: &str) -> String {
        format!(
            "/api/agents/{}/telegram{suffix}",
            Self::path_segment(agent_id)
        )
    }

    /// Model catalog of one provider profile (web `settingsApi.models`).
    pub async fn list_provider_models(
        &self,
        profile_id: &str,
    ) -> Result<Vec<AvailableModel>, ApiError> {
        self.get(&format!(
            "/api/providers/{}/models",
            Self::path_segment(profile_id)
        ))
        .await
    }

    /// Changes a bot's model or effort without touching the rest of its definition.
    pub async fn update_agent_setup(
        &self,
        patch: &AgentSetupPatch,
    ) -> Result<AgentSummary, ApiError> {
        let body =
            serde_json::to_value(patch).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/agents", Some(&body)).await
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

    /// Changes only the editable personality body, including an empty body to clear it.
    pub async fn update_agent_personality(
        &self,
        agent_id: &str,
        personality: &str,
    ) -> Result<AgentSummary, ApiError> {
        self.update_agent_fields(agent_id, json!({ "systemPrompt": personality }))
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
        let mut main: AgentSummary = self.get("/api/agents/main").await?;
        main.is_main = true;
        Ok(main)
    }

    pub async fn rename_main_bot(&self, display_name: &str) -> Result<AgentSummary, ApiError> {
        let body = json!({ "name": "main", "displayName": display_name });
        self.post_json("/api/agents", Some(&body)).await
    }

    pub async fn persist_agent(
        &self,
        request: &PersistAgentRequest,
    ) -> Result<AgentSummary, ApiError> {
        let body =
            serde_json::to_value(request).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/agents", Some(&body)).await
    }

    pub async fn list_team_activity(
        &self,
        agent: Option<&str>,
        before: Option<&str>,
        limit: usize,
    ) -> Result<TeamActivityPage, ApiError> {
        let mut path = format!("/api/team-activity?limit={limit}&excludeRootSource=telegram_dm");
        if let Some(agent_id) = agent.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = write!(path, "&agent={}", Self::path_segment(agent_id));
        }
        if let Some(cursor) = before.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = write!(path, "&before={}", Self::path_segment(cursor));
        }
        self.get(&path).await
    }

    pub async fn assign_agent_work(
        &self,
        agent_id: &str,
        message: &str,
    ) -> Result<Value, ApiError> {
        let body = json!({ "message": message });
        self.post_json(
            &format!("/api/agents/{}/assign", Self::path_segment(agent_id)),
            Some(&body),
        )
        .await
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

    pub async fn get_provider_usage(&self) -> Result<Vec<SubscriptionMetrics>, ApiError> {
        self.get("/api/providers/usage").await
    }

    pub async fn get_cli_providers(&self) -> Result<Vec<CliProviderStatus>, ApiError> {
        self.get("/api/providers/clis").await
    }

    pub async fn refresh_cli_providers(&self) -> Result<Vec<CliProviderStatus>, ApiError> {
        self.post_json("/api/providers/clis/refresh", None).await
    }

    pub async fn get_capabilities(&self) -> Result<SystemCapabilitiesResponse, ApiError> {
        self.get("/api/system/capabilities").await
    }

    pub async fn get_version_status(&self) -> Result<UpdateStatusSnapshot, ApiError> {
        self.get("/api/version/status").await
    }

    pub async fn patch_version_mode(
        &self,
        mode: UpdateMode,
    ) -> Result<UpdateStatusSnapshot, ApiError> {
        let body = json!({ "mode": mode });
        self.send_json(Method::PATCH, "/api/version/mode", Some(&body))
            .await
    }

    pub async fn post_version_check(&self) -> Result<UpdateStatusSnapshot, ApiError> {
        self.post_json("/api/version/check", None).await
    }

    pub async fn post_version_retry(&self) -> Result<UpdateStatusSnapshot, ApiError> {
        self.post_json("/api/version/retry", None).await
    }

    pub async fn post_version_deploy(&self, deployment_id: &str) -> Result<Value, ApiError> {
        self.post_json(
            "/api/version/deploy",
            Some(&json!({ "deploymentId": deployment_id })),
        )
        .await
    }

    /// Asks the managed launcher to install the staged update, as `rushdino upgrade` does.
    pub async fn post_version_upgrade(&self) -> Result<Value, ApiError> {
        self.post_json("/api/version/upgrade", None).await
    }

    pub async fn dictation_capabilities(&self) -> Result<DictationCapabilities, ApiError> {
        self.get("/api/dictation/capabilities").await
    }

    pub fn dictation_ws_request(
        &self,
    ) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, ApiError> {
        self.signed_ws_request("/api/ws/dictation")
    }

    pub fn client_gateway_ws_request(
        &self,
    ) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, ApiError> {
        self.signed_ws_request("/api/ws/client-gateway")
    }

    fn signed_ws_request(
        &self,
        path: &str,
    ) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, ApiError> {
        use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue};

        let url = websocket_url(&self.base_url, path)?;
        let mut request = url
            .into_client_request()
            .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        let auth = self.authorization("GET", path, b"");
        let value =
            HeaderValue::from_str(&auth).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        request.headers_mut().insert("authorization", value);
        Ok(request)
    }
}

/// Streams `response` into the new file `dest` (owner-only on Unix), calling `progress` with
/// the bytes written so far, and returns how many were written.
async fn save_response(
    mut response: reqwest::Response,
    dest: &std::path::Path,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<u64, ApiError> {
    use tokio::io::AsyncWriteExt as _;

    let local = |e: std::io::Error| ApiError::new(format!("{}: {e}", dest.display()), None, None);
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(dest).await.map_err(local)?;
    let mut written = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        ApiError::new(format!("Download interrupted: {e}"), None, None).with_retryable(true)
    })? {
        file.write_all(&chunk).await.map_err(local)?;
        written += chunk.len() as u64;
        progress(written);
    }
    file.flush().await.map_err(local)?;
    file.sync_all().await.map_err(local)?;
    Ok(written)
}

fn agent_update_request(agent_id: &str, mut fields: Value) -> (Method, String, Value) {
    if agent_id == "main" {
        fields
            .as_object_mut()
            .expect("agent fields are an object")
            .insert("name".into(), json!("main"));
        (Method::POST, "/api/agents".into(), fields)
    } else {
        (
            Method::PATCH,
            format!("/api/agents/{}", ApiClient::path_segment(agent_id)),
            fields,
        )
    }
}

#[cfg(test)]
mod agent_update_tests {
    use super::*;

    #[test]
    fn main_and_peer_updates_use_their_supported_routes_and_only_requested_fields() {
        for field in [
            json!({"displayName": "Dino"}),
            json!({"description": ""}),
            json!({"systemPrompt": "Kind"}),
            json!({"avatar": {"shape": "circle"}}),
        ] {
            let (method, path, body) = agent_update_request("main", field.clone());
            assert_eq!(method, Method::POST);
            assert_eq!(path, "/api/agents");
            assert_eq!(body.get("name"), Some(&json!("main")));
            assert_eq!(body.as_object().unwrap().len(), 2);
            let (method, path, body) = agent_update_request("peer/a", field.clone());
            assert_eq!(method, Method::PATCH);
            assert_eq!(path, "/api/agents/peer%2Fa");
            assert_eq!(body, field);
        }
    }
}

pub(crate) fn websocket_url(base_url: &str, path: &str) -> Result<String, ApiError> {
    let trimmed = base_url.trim_end_matches('/');
    let ws_base = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_owned()
    } else {
        return Err(ApiError::new(
            format!("unsupported server url scheme: {base_url}"),
            None,
            None,
        ));
    };
    Ok(format!("{ws_base}{path}"))
}

#[cfg(test)]
#[path = "api_error_tests.rs"]
mod api_error_tests;
