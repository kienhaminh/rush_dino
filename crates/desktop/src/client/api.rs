use std::fmt::Write as _;
use std::time::Duration;

use futures::StreamExt;
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::mpsc;

use crate::client::signer::Signer;
use crate::models::{
    AgentListResponse, AgentRuntime, AgentSummary, AttentionResponse, BotTaskListResponse,
    AgentSetupPatch, AvailableModel, BotTelegramStatus, BundledSpaceSpec, ChatRequest, ChatResponse,
    ChatSteering, CompactConversationResponse, ConversationDetail, ConversationHistory,
    ConversationListResponse, ConversationRun, ConversationUpdates, CreateConversationRequest,
    DeleteAgentResponse, HealthResponse, InputRequestDecision, InputRequestListResponse,
    InputRequestResponse, InputRequestStatus, InstallSpaceRequest, MetricsResponse,
    PersistAgentRequest, ProviderProfileSummary, QuerySpaceRequest, RunDetailResponse,
    RunListResponse, SpaceView, SubscriptionMetrics, SystemCapabilitiesResponse, TeamActivityPage,
    ThinkingLevelResponse, ToggleSpaceRequest, UninstallSpaceResponse, WebLaunchTokenResponse,
};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{message}")]
pub struct ApiError {
    pub message: String,
    pub status_code: Option<u16>,
    pub code: Option<String>,
}

impl ApiError {
    pub fn new(message: impl Into<String>, status_code: Option<u16>, code: Option<String>) -> Self {
        Self {
            message: message.into(),
            status_code,
            code,
        }
    }

    pub fn is_resync_required(&self) -> bool {
        self.status_code == Some(409)
            && self.code.as_deref() == Some("conversation_resync_required")
    }

    /// The server's own sentence from an `{"error": "..."}` body, without the error kind
    /// prefix (`validation error: `); `None` for a bare code or an empty or non-JSON body.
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

    fn parse_error_code(body: &[u8]) -> Option<String> {
        let parsed: Value = serde_json::from_slice(body).ok()?;
        let err = parsed.get("error")?.as_str()?;
        let code = err.split(':').next().unwrap_or(err).trim();
        if code.is_empty() || code.contains(' ') {
            None
        } else {
            Some(code.to_owned())
        }
    }
}

/// Authenticated HTTP + SSE client for the RushDino server.
#[derive(Debug, Clone)]
pub struct ApiClient {
    pub base_url: String,
    secret: Vec<u8>,
    client: Client,
}

impl ApiClient {
    pub fn new(base_url: impl Into<String>, secret_hex: &str) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client construction failed");
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            secret: Signer::decode_hex(secret_hex),
            client,
        }
    }

    pub fn authorization(&self, method: &str, path: &str, body: &[u8]) -> String {
        Signer::authorization(&self.secret, method, path, body)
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
            req = req
                .header("Content-Type", "application/json")
                .body(body_bytes);
        }

        let response = req
            .send()
            .await
            .map_err(|e| ApiError::new(format!("HTTP request failed: {e}"), None, None))?;
        let status = response.status();
        let data = response
            .bytes()
            .await
            .map_err(|e| ApiError::new(format!("Failed reading response body: {e}"), None, None))?;

        if !status.is_success() {
            if path.starts_with("/api/commands/v1/")
                && let Ok(parsed) = serde_json::from_slice::<Value>(&data)
                && let Some(msg) = parsed.pointer("/error/message").and_then(Value::as_str)
            {
                let code = parsed
                    .pointer("/error/code")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                return Err(ApiError::new(msg, Some(status.as_u16()), code));
            }
            let code = ApiError::parse_error_code(&data);
            let message = ApiError::parse_error_message(&data)
                .unwrap_or_else(|| format!("Server returned HTTP {}", status.as_u16()));
            return Err(ApiError::new(message, Some(status.as_u16()), code));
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

    pub async fn get_conversation(
        &self,
        conversation_id: &str,
        include_pending: bool,
    ) -> Result<ConversationDetail, ApiError> {
        let seg = Self::path_segment(conversation_id);
        let path = if include_pending {
            format!("/api/conversations/{seg}?pending=true")
        } else {
            format!("/api/conversations/{seg}")
        };
        self.get(&path).await
    }

    pub async fn get_session(&self, session_id: &str) -> Result<ConversationDetail, ApiError> {
        let seg = Self::path_segment(session_id);
        self.get(&format!("/api/sessions/{seg}")).await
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

    pub async fn compact_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<CompactConversationResponse, ApiError> {
        let seg = Self::path_segment(conversation_id);
        self.post_json(
            &format!("/api/conversations/{seg}/compact"),
            Some(&json!({})),
        )
        .await
    }

    pub async fn list_runs(
        &self,
        conversation_id: Option<&str>,
        limit: Option<i64>,
    ) -> Result<RunListResponse, ApiError> {
        let mut params = Vec::new();
        if let Some(cid) = conversation_id {
            params.push(format!("conversationId={}", Self::path_segment(cid)));
        }
        if let Some(lim) = limit {
            params.push(format!("limit={lim}"));
        }
        let path = if params.is_empty() {
            "/api/runs".to_owned()
        } else {
            format!("/api/runs?{}", params.join("&"))
        };
        self.get(&path).await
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

    pub async fn abort_run(&self, run_id: &str) -> Result<ConversationRun, ApiError> {
        self.post_json(
            &format!("/api/runs/{}/abort", Self::path_segment(run_id)),
            None,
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

    // --- Chat & InputRequests ---

    pub async fn send_chat(&self, request: &ChatRequest) -> Result<ChatResponse, ApiError> {
        let body =
            serde_json::to_value(request).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        let bytes =
            serde_json::to_vec(&body).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        let resp = self
            .request_bytes(
                Method::POST,
                "/api/chat",
                Some(bytes),
                Some(Duration::from_secs(300)),
            )
            .await?;
        serde_json::from_slice(&resp).map_err(|e| {
            ApiError::new(
                format!("JSON decode error on POST /api/chat: {e}"),
                None,
                None,
            )
        })
    }

    pub async fn list_input_requests(&self) -> Result<InputRequestListResponse, ApiError> {
        self.get("/api/input-requests").await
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
        displayed_command: Option<&str>,
    ) -> Result<InputRequestResponse, ApiError> {
        let status = if values.is_some() {
            InputRequestStatus::Submitted
        } else {
            InputRequestStatus::Cancelled
        };
        let decision = InputRequestDecision {
            status,
            displayed_command: if values.is_some() {
                displayed_command.map(str::to_owned)
            } else {
                None
            },
            values,
        };
        self.resolve_input_request(request_id, &decision).await
    }

    pub async fn set_thinking_level(&self, level: &str) -> Result<ThinkingLevelResponse, ApiError> {
        self.send_json(
            Method::PATCH,
            "/api/system/thinking-level",
            Some(&json!({ "level": level })),
        )
        .await
    }

    /// Streams SSE `event: changed` notifications from `/api/conversations/:id/events`.
    pub async fn watch_conversation_events(
        &self,
        conversation_id: &str,
        connected_tx: mpsc::UnboundedSender<bool>,
        changed_tx: mpsc::UnboundedSender<()>,
    ) -> Result<(), ApiError> {
        let path = format!(
            "/api/conversations/{}/events",
            Self::path_segment(conversation_id)
        );
        let url = format!("{}{}", self.base_url, path);
        let auth = self.authorization("GET", &path, &[]);

        let sse_client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| ApiError::new(e.to_string(), None, None))?;

        let response = sse_client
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
                    if line.len() > 4096 {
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
                    if event == "changed" && has_data {
                        let _ = changed_tx.send(());
                    }
                    event.clear();
                    has_data = false;
                } else if let Some(rest) = text.strip_prefix("event:") {
                    event = rest.strip_prefix(' ').unwrap_or(rest).to_owned();
                } else if text.starts_with("data:") || text == "data" {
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

    pub async fn list_tasks(&self) -> Result<BotTaskListResponse, ApiError> {
        self.get("/api/tasks").await
    }

    pub async fn get_attention(&self) -> Result<AttentionResponse, ApiError> {
        self.get("/api/attention").await
    }

    pub async fn get_agent_telegram(&self, agent_id: &str) -> Result<BotTelegramStatus, ApiError> {
        self.get(&Self::telegram_path(agent_id, "")).await
    }

    /// `PUT /api/agents/:id/telegram` with the BotFather token in the body (never the URL).
    pub async fn connect_agent_telegram<T: serde::de::DeserializeOwned>(
        &self,
        agent_id: &str,
        bot_token: &str,
    ) -> Result<T, ApiError> {
        let body = serde_json::json!({ "botToken": bot_token });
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
        format!("/api/agents/{}/telegram{suffix}", Self::path_segment(agent_id))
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

    pub async fn get_main_agent(&self) -> Result<AgentSummary, ApiError> {
        self.get("/api/agents/main").await
    }

    pub async fn persist_agent(
        &self,
        request: &PersistAgentRequest,
    ) -> Result<AgentSummary, ApiError> {
        let body =
            serde_json::to_value(request).map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/agents", Some(&body)).await
    }

    pub async fn delete_agent(&self, agent_id: &str) -> Result<DeleteAgentResponse, ApiError> {
        self.send_json(
            Method::DELETE,
            &format!("/api/agents/{}", Self::path_segment(agent_id)),
            None,
        )
        .await
    }

    pub async fn get_agent_runtime(&self, agent_id: &str) -> Result<AgentRuntime, ApiError> {
        self.get(&format!(
            "/api/agents/{}/runtime",
            Self::path_segment(agent_id)
        ))
        .await
    }

    pub async fn resume_agent(&self, agent_id: &str) -> Result<AgentSummary, ApiError> {
        self.post_json(
            &format!("/api/agents/{}/resume", Self::path_segment(agent_id)),
            None,
        )
        .await
    }

    pub async fn list_team_activity(
        &self,
        agent: Option<&str>,
        before: Option<&str>,
        limit: usize,
    ) -> Result<TeamActivityPage, ApiError> {
        let mut path = format!("/api/team-activity?limit={limit}");
        if let Some(agent_id) = agent.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = write!(path, "&agent={}", Self::path_segment(agent_id));
        }
        if let Some(cursor) = before.map(str::trim).filter(|s| !s.is_empty()) {
            let _ = write!(path, "&before={}", Self::path_segment(cursor));
        }
        self.get(&path).await
    }

    pub async fn assign_agent_work(&self, agent_id: &str, message: &str) -> Result<Value, ApiError> {
        let body = json!({ "message": message });
        self.post_json(
            &format!("/api/agents/{}/assign", Self::path_segment(agent_id)),
            Some(&body),
        )
        .await
    }

    // --- Spaces ---

    pub async fn list_spaces(&self) -> Result<Vec<SpaceView>, ApiError> {
        self.get("/api/spaces").await
    }

    pub async fn list_space_catalog(&self) -> Result<Vec<BundledSpaceSpec>, ApiError> {
        self.get("/api/spaces/catalog").await
    }

    pub async fn install_space(&self, source: &str) -> Result<SpaceView, ApiError> {
        let body = serde_json::to_value(InstallSpaceRequest {
            source: source.to_owned(),
        })
        .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json("/api/spaces/install", Some(&body)).await
    }

    pub async fn toggle_space(
        &self,
        space_id: &str,
        enabled: Option<bool>,
    ) -> Result<SpaceView, ApiError> {
        let body = serde_json::to_value(ToggleSpaceRequest { enabled })
            .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json(
            &format!("/api/spaces/{}/toggle", Self::path_segment(space_id)),
            Some(&body),
        )
        .await
    }

    pub async fn query_space(
        &self,
        space_id: &str,
        tool: &str,
        args: Value,
    ) -> Result<Value, ApiError> {
        let body = serde_json::to_value(QuerySpaceRequest {
            tool: tool.to_owned(),
            args,
        })
        .map_err(|e| ApiError::new(e.to_string(), None, None))?;
        self.post_json(
            &format!("/api/spaces/{}/query", Self::path_segment(space_id)),
            Some(&body),
        )
        .await
    }

    pub async fn uninstall_space(
        &self,
        space_id: &str,
    ) -> Result<UninstallSpaceResponse, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/uninstall", Self::path_segment(space_id)),
            None,
        )
        .await
    }

    pub async fn issue_web_launch_token(&self) -> Result<WebLaunchTokenResponse, ApiError> {
        self.post_json("/api/web/launch-tokens", None).await
    }

    // --- Settings / Providers / Metrics / Usage ---

    pub async fn get_config(&self) -> Result<Value, ApiError> {
        self.get("/api/config").await
    }

    pub async fn patch_config(&self, patch: Value) -> Result<Value, ApiError> {
        self.send_json(Method::PATCH, "/api/config", Some(&patch))
            .await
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

    pub async fn update_profile(&self, id: &str, payload: Value) -> Result<Value, ApiError> {
        self.send_json(
            Method::PUT,
            &format!("/api/profiles/{}", Self::path_segment(id)),
            Some(&payload),
        )
        .await
    }

    pub async fn delete_profile(&self, id: &str) -> Result<Value, ApiError> {
        self.send_json(
            Method::DELETE,
            &format!("/api/profiles/{}", Self::path_segment(id)),
            None,
        )
        .await
    }

    pub async fn get_metrics(
        &self,
        range: &str,
        tz_offset_minutes: i32,
    ) -> Result<MetricsResponse, ApiError> {
        self.get(&format!(
            "/api/metrics?range={}&tzOffsetMinutes={tz_offset_minutes}",
            Self::path_segment(range)
        ))
        .await
    }

    pub async fn get_provider_usage(&self) -> Result<Vec<SubscriptionMetrics>, ApiError> {
        self.get("/api/providers/usage").await
    }

    pub async fn get_capabilities(&self) -> Result<SystemCapabilitiesResponse, ApiError> {
        self.get("/api/system/capabilities").await
    }
}

#[cfg(test)]
#[path = "api_error_tests.rs"]
mod api_error_tests;
