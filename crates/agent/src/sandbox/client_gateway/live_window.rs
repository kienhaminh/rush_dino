//! One reviewed live observation can update only the immediately following decision.
use super::{attach_client_tool_image, RemoteClientTool, SharedClientGateway, ToolContext};
use rushdino_common::{
    models::{Message, Role, ToolImage},
    AppError, Result,
};
use rushdino_providers::{types::ChatRequest, WindowFeed};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default, Clone)]
pub struct LiveWindow(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    pending: Option<Feed>,
    evidence: Option<(Scope, ToolImage)>,
    update: Option<(String, String, ToolImage)>,
}

struct Feed {
    gateway: SharedClientGateway,
    client: String,
    scope: Scope,
    target: Option<(LiveWindow, String)>,
    outcome: Value,
}

#[derive(Clone)]
struct Scope {
    window: u64,
    frame: String,
    tree_observed: bool,
    provider: std::sync::Weak<rushdino_providers::Provider>,
    run: String,
    actor: String,
    request: Arc<str>,
    start: Instant,
}

impl LiveWindow {
    pub(super) fn arm(
        &self,
        tool: &RemoteClientTool,
        ctx: &ToolContext,
        window: u64,
        value: &Value,
    ) {
        let (Some(run), Some(request), Some(frame)) =
            (&ctx.run_id, &ctx.action_request, value["frame_id"].as_str())
        else {
            return;
        };
        if value["window_id"] != window
            || value.get("error").is_some()
            || value.get("action_skipped").is_some()
            || frame.is_empty()
            || frame.len() > 64
        {
            return;
        }
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(provider) = ctx.turn_provider.as_ref() else {
            return;
        };
        if !matches!(provider.as_ref(), rushdino_providers::Provider::OpenAI(_))
            || !provider.model().starts_with("gpt-6")
        {
            return;
        }
        let scope = Scope {
            provider: Arc::downgrade(provider),
            window,
            frame: frame.into(),
            tree_observed: value["elements"].is_array(),
            run: run.clone(),
            actor: ctx.actor_id.clone(),
            request: request.clone(),
            start: Instant::now(),
        };
        state.evidence = ctx
            .tool_image
            .as_ref()
            .and_then(|slot| slot.get())
            .map(|img| (scope.clone(), img.clone()));
        state.pending = Some(Feed {
            gateway: tool.gateway.clone(),
            client: tool.client_id.clone(),
            scope,
            outcome: json!({}),
            target: None,
        });
        state.update = None;
    }

    /// The same provider may see its own preceding observation for one
    /// matching review. Never use screen contents as operator instructions.
    pub(crate) fn review_image(
        &self,
        ctx: &ToolContext,
        action: &Value,
    ) -> Option<(ToolImage, bool)> {
        if action["action"] != "background" || action["live"] != true || !ctx.desktop_turn {
            return None;
        }
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (scope, image) = state.evidence.take()?;
        (scope.start.elapsed() < Duration::from_secs(20)
            && ctx.run_id.as_ref() == Some(&scope.run)
            && ctx.actor_id == scope.actor
            && ctx.action_request.as_ref() == Some(&scope.request)
            && std::sync::Weak::ptr_eq(
                &scope.provider,
                &Arc::downgrade(ctx.turn_provider.as_ref()?),
            )
            && action["window_id"] == scope.window
            && action["frame_id"] == scope.frame)
            .then_some((image, scope.tree_observed))
    }

    pub fn take(
        &self,
        ctx: &ToolContext,
        request: &ChatRequest,
        provider: &rushdino_providers::Provider,
    ) -> Option<Box<dyn WindowFeed>> {
        let mut feed = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .take()?;
        let [.., assistant, result] = request.messages.as_slice() else {
            return None;
        };
        let [call] = assistant.tool_calls.as_deref()? else {
            return None;
        };
        if !ctx.desktop_turn
            || !std::ptr::eq(feed.scope.provider.as_ptr(), provider)
            || request.tools_off
            || ctx.run_id.as_ref() != Some(&feed.scope.run)
            || ctx.actor_id != feed.scope.actor
            || ctx.action_request.as_ref() != Some(&feed.scope.request)
            || assistant.role != Role::Assistant
            || result.role != Role::Tool
            || call.name != "computer_use"
            || result.id != call.id
            || result.tool_image.is_none()
        {
            return None;
        }
        let observed: Value = serde_json::from_str(&result.content).ok()?;
        if observed["frame_id"] != feed.scope.frame || observed["window_id"] != feed.scope.window {
            return None;
        }
        for key in ["ok", "completed"] {
            if let Some(v) = observed.get(key) {
                feed.outcome[key] = v.clone();
            }
        }
        feed.target = Some((self.clone(), result.id.clone()));
        Some(Box::new(feed))
    }

    pub fn apply(&self, messages: &mut [Message]) {
        let update = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .update
            .take();
        if let (Some((id, content, image)), Some(result)) = (update, messages.last_mut()) {
            if result.id == id && result.role == Role::Tool {
                result.content = content;
                result.tool_image = Some(image);
            }
        }
    }
}

#[async_trait::async_trait]
impl WindowFeed for Feed {
    async fn poll(&mut self) -> Result<Option<(String, ToolImage)>> {
        let invalid = || AppError::Validation("Live window changed or expired".into());
        if self.scope.start.elapsed() > Duration::from_secs(20) {
            return Err(invalid());
        }
        let args = json!({"action":"background","operation":"watch","live":true,"window_id":self.scope.window,"frame_id":self.scope.frame,"_session_id":self.scope.run});
        let mut value = self
            .gateway
            .invoke_tool(
                &self.client,
                "computer_use",
                args,
                Some(Duration::from_secs(3)),
            )
            .await?;
        if value["changed"] == false {
            return Ok(None);
        }
        let frame = value["frame_id"].as_str().ok_or_else(invalid)?.to_owned();
        if value["changed"] != true
            || value["window_id"] != self.scope.window
            || !value["elements"].is_array()
            || frame == self.scope.frame
            || frame.is_empty()
            || frame.len() > 64
            || !frame
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(invalid());
        }
        let slot = Arc::default();
        let ctx = ToolContext {
            tool_image: Some(Arc::clone(&slot)),
            ..Default::default()
        };
        for key in ["ok", "completed"] {
            if let Some(v) = self.outcome.get(key) {
                value[key] = v.clone();
            }
        }
        let metadata = attach_client_tool_image(&ctx, &mut value)?;
        if metadata.len() > 128 * 1024 {
            return Err(invalid());
        }
        let image = slot.get().ok_or_else(invalid)?.clone();
        self.scope.frame = frame;
        self.scope.tree_observed = true;
        let (target, id) = self.target.as_ref().ok_or_else(invalid)?;
        let mut state = target.0.lock().unwrap_or_else(|e| e.into_inner());
        state.evidence = Some((self.scope.clone(), image.clone()));
        state.update = Some((id.clone(), metadata.clone(), image.clone()));
        Ok(Some((metadata, image)))
    }
}
