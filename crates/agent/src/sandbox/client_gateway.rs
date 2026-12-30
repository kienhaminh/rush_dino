//! `ClientGateway` trait and `RemoteClientTool` adapter.
//!
//! When a Local Client connects over WSS/RPC and advertises its `RemoteToolSpec`s,
//! the server's `AxumClientGateway` wraps each spec in a `RemoteClientTool` and
//! registers it into `ToolRegistry` under `ToolSource::Client(client_id)`.

mod live_window;
mod navigation;
pub use live_window::LiveWindow;

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_client_rpc::{computer_use, EncodedToolImage, TOOL_IMAGE_FIELD};
pub use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
use rushdino_common::{models::ToolImage, AppError, Result};
use serde_json::Value;

use crate::tool_contract::{Tool, ToolCategory, ToolContext, ToolMetadata};

/// Raw `SKILL.md` contents and canonical path fetched from a connected Local Client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSkillContent {
    pub content: String,
    pub path: String,
}

#[async_trait]
pub trait ClientGateway: Send + Sync {
    async fn invoke_tool(
        &self,
        client_id: &str,
        tool_name: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> Result<Value>;

    async fn read_skill(
        &self,
        _client_id: &str,
        _name: &str,
    ) -> Result<Option<RemoteSkillContent>> {
        Ok(None)
    }
}

pub type SharedClientGateway = Arc<dyn ClientGateway>;

#[derive(Clone, Copy, PartialEq)]
enum Realtime {
    Ordered,
    Adaptive,
}

/// A `Tool` backed by a connected Local Client over `ClientGateway`.
pub struct RemoteClientTool {
    client_id: String,
    spec: RemoteToolSpec,
    gateway: SharedClientGateway,
    navigation: Option<Box<navigation::Navigation>>,
    watch: bool,
    realtime: Option<Realtime>,
}

impl RemoteClientTool {
    pub fn new(
        client_id: impl Into<String>,
        spec: RemoteToolSpec,
        gateway: SharedClientGateway,
    ) -> Self {
        // A device advertises availability. Only the shared contract defines computer control.
        let mut realtime = None;
        let mut navigation = None;
        let watch = spec.name == computer_use::NAME && spec.parameters["x-window-watch"] == true;
        let spec = if spec.name == computer_use::NAME {
            let supports = |action: &str| {
                spec.parameters["properties"]["action"]["enum"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == action))
            };
            let extended = ["execute", "tree", "press"].into_iter().all(supports);
            let mut spec = if extended && supports("background_windows") && supports("background") {
                let fields = &spec.parameters["properties"];
                if fields["live"]["type"] == "boolean" && fields["frame_id"]["type"] == "string" {
                    if spec.parameters["x-local-navigation"] == true {
                        navigation = Some(Box::default());
                    }
                    let mut trusted = if fields["operation"]["enum"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op == "clicks"))
                        && fields["labels"]["type"] == "array"
                    {
                        if fields["operation"]["enum"]
                            .as_array()
                            .is_some_and(|ops| ops.iter().any(|op| op == "realtime"))
                        {
                            if spec.parameters["x-realtime-goal"] == true {
                                realtime = Some(Realtime::Adaptive);
                                computer_use::realtime_spec()
                            } else {
                                realtime = Some(Realtime::Ordered);
                                computer_use::ordered_realtime_spec()
                            }
                        } else {
                            computer_use::spec()
                        }
                    } else {
                        computer_use::live_spec()
                    };
                    if let Some(map) = trusted.parameters.as_object_mut() {
                        map.remove("x-local-navigation");
                        map.remove("x-window-watch");
                        map.remove("x-realtime-goal");
                    }
                    trusted
                } else {
                    computer_use::background_spec()
                }
            } else {
                computer_use::supported_spec(extended)
            };
            spec.description = crate::tool_catalog::COMPUTER_USE.description.into();
            if spec.parameters["properties"].get("live").is_some() {
                spec.description.push_str(" When the user names one app, prefer action=background_windows with app (exact app name only) to list and read its unique live tree in one call. Use the returned window_id. Otherwise list without app then request tree with live=true. For every click, type and scroll on that window you MUST set live=true and copy frame_id from the latest observation. Use the returned image directly. Request a live screenshot only if needed.");
            }
            if spec.parameters["properties"].get("labels").is_some() {
                spec.description.push_str(" For a predictable sequence of stable buttons prefer one background operation=clicks with live=true, the preceding tree frame_id and labels in order. Use separate actions for dialogs, external effects or decisions that need intermediate results. If interrupted check completed and inspect the window before continuing. Never replay a completed prefix.");
            }
            if let Some(mode) = realtime {
                spec.description.push_str(" Only when the user explicitly requests realtime control and sharing this background window with ChatGPT, use operation=realtime with live=true and the latest frame_id. Never use for typing, dialogs, external effects or sensitive content.");
                if mode == Realtime::Adaptive {
                    spec.description.push_str(" For a reversible navigation goal, omit labels so ChatGPT can choose up to 8 button presses one at a time from fresh observations. For a fixed sequence supply labels.");
                }
            }
            spec
        } else {
            spec
        };
        Self {
            client_id: client_id.into(),
            spec,
            gateway,
            navigation,
            watch,
            realtime,
        }
    }

    fn category(&self) -> ToolCategory {
        match self.spec.category.as_deref() {
            Some("files") => ToolCategory::Files,
            Some("runtime") => ToolCategory::Runtime,
            Some("web") => ToolCategory::Web,
            Some("agents") => ToolCategory::Agents,
            Some("skills") => ToolCategory::Skills,
            Some("messaging") => ToolCategory::Messaging,
            _ => ToolCategory::Registered,
        }
    }
}

#[async_trait]
impl Tool for RemoteClientTool {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn description(&self) -> &str {
        &self.spec.description
    }

    fn parameters(&self) -> Value {
        self.spec.parameters.clone()
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        if self.spec.name == computer_use::NAME
            && (!ctx.desktop_turn
                || ctx.turn != crate::caller::TurnAuthority::Operator
                || ctx.delegation_depth != 0
                || ctx.read_only
                || ctx.run_id.is_none()
                || ctx.is_task())
        {
            return false;
        }
        let vision_ok = !matches!(self.spec.name.as_str(), "view_image" | computer_use::NAME)
            || ctx
                .turn_provider
                .as_deref()
                .is_some_and(|p| p.supports_tool_images());
        crate::channel_turn::channel_of_context(ctx).is_none()
            && ctx.telegram_card_dm_id.is_none()
            && ctx.channel_receipt_id.is_none()
            && !ctx.channel_group
            && ctx.space_binding.allows_client_tool(&self.spec.name)
            && ctx.turn != crate::caller::TurnAuthority::Background
            && vision_ok
    }

    fn metadata(&self) -> ToolMetadata {
        let mut meta = ToolMetadata::client(
            self.client_id.clone(),
            self.spec.name.clone(),
            self.category(),
        )
        .with_concurrency_safe(self.spec.concurrency_safe);
        if let Some(secs) = self.spec.timeout_secs {
            meta = meta.with_timeout(Duration::from_secs(secs));
        }
        meta
    }

    fn returns_outside_content(&self, _args: &Value) -> bool {
        matches!(self.spec.name.as_str(), "view_image" | computer_use::NAME)
    }

    fn concurrency_safe(&self) -> bool {
        self.spec.concurrency_safe
    }

    fn timeout(&self) -> Option<Duration> {
        if self.spec.name == computer_use::NAME {
            return Some(Duration::from_secs(if self.realtime.is_some() {
                90
            } else {
                40
            }));
        }
        self.spec
            .timeout_secs
            .map(Duration::from_secs)
            .or_else(|| Some(Duration::from_secs(60)))
    }

    async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
        if !self.offered(ctx) {
            return Err(AppError::Agent(
                "Local client tools are unavailable from external channels".to_owned(),
            ));
        }
        let mut args = args;
        let desktop = self.spec.name == computer_use::NAME;
        let mut previous = self
            .navigation
            .as_ref()
            .map(|_| navigation::Previous::from_args(&args));
        let mut scroll = None;
        if desktop {
            if args["operation"] == "watch" {
                return Err(AppError::Validation("Window refresh is internal".into()));
            }
            // Named lookup is a gateway operation. Only the two existing wire
            // actions may reach the client, and only after a single joint review.
            let named = args["action"] == "background_windows" && args.get("app").is_some();
            let mut wire = args.clone();
            if named {
                let app = args["app"].as_str().unwrap_or_default();
                if self.spec.parameters["properties"].get("live").is_none()
                    || app.trim().is_empty()
                    || app.chars().count() > 128
                    || app.chars().any(char::is_control)
                    || !ctx
                        .action_request
                        .as_deref()
                        .is_some_and(|r| r.to_lowercase().contains(&app.to_lowercase()))
                {
                    return Err(AppError::Validation(
                        "List background_windows without app, then select a window.".into(),
                    ));
                }
                // Named lookup already includes the live tree. Accept an explicit
                // true, but never turn an explicit opt-out into capture.
                if wire["live"] == true {
                    wire.as_object_mut().unwrap().remove("live");
                }
                wire.as_object_mut().unwrap().remove("app");
            }
            if args["operation"] == "realtime" {
                if self.realtime.is_none()
                    || args.get("text").is_some()
                    || args["action"] != "background"
                {
                    return Err(AppError::Validation(
                        "Realtime requires a supported desktop and gateway-provided request".into(),
                    ));
                }
                if self.realtime == Some(Realtime::Ordered) && args.get("labels").is_none() {
                    return Err(AppError::Validation(
                        "Update RushDino Desktop for adaptive realtime navigation".into(),
                    ));
                }
                let intent = ctx
                    .action_request
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("Missing operator request".into()))?;
                wire["text"] = Value::from(intent);
                args["text"] = Value::from(intent);
            }
            let action = computer_use::parse(wire).map_err(AppError::Validation)?;
            if named {
                args["also_review"] = Value::from("Read the live accessibility tree and capture an image of the sole matching background window of this app. No other windows will be returned.");
            }
            if !self.spec.parameters["properties"]["action"]["enum"]
                .as_array()
                .is_some_and(|names| names.contains(&args["action"]))
            {
                return Err(AppError::Validation(
                    "Update RushDino Desktop to use this action".into(),
                ));
            }
            if args.get("live").is_some()
                && self.spec.parameters["properties"].get("live").is_none()
            {
                return Err(AppError::Validation(
                    "Update RushDino Desktop to use live observation".into(),
                ));
            }
            if args["operation"] == "clicks"
                && self.spec.parameters["properties"].get("labels").is_none()
            {
                return Err(AppError::Validation(
                    "Update RushDino Desktop to use ordered clicks".into(),
                ));
            }
            if action.needs_review() {
                use crate::boundary_review::{review_computer, Review};
                let start = std::time::Instant::now();
                let verdict = if let Some(nav) = &self.navigation {
                    let decision = nav.decide(ctx, &args, action.local_navigation()).await;
                    tracing::debug!(
                        local_navigation = decision.local,
                        next_scroll = decision.scroll.is_some(),
                        "Navigation review"
                    );
                    if decision.local {
                        args["_local_navigation"] = Value::Bool(true);
                    }
                    scroll = decision.scroll.zip(args["window_id"].as_u64());
                    decision.verdict
                } else {
                    review_computer(ctx, navigation::review_system(&args), args.clone(), 120).await
                };
                tracing::debug!(
                    review_ms = start.elapsed().as_millis() as u64,
                    "Desktop review"
                );
                match verdict {
                    Review::Allow => {}
                    Review::Deny(reason) => {
                        return Err(AppError::Validation(format!(
                            "Computer control denied: {reason}"
                        )));
                    }
                    Review::Uncertain => {
                        return Err(AppError::Validation(
                            "Computer action not approved. Check the current target or simplify the step.".into(),
                        ));
                    }
                }
            }
            let run = ctx
                .run_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("Missing desktop run".into()))?;
            if named {
                if ctx.tool_image.is_none() {
                    return Err(AppError::Validation(
                        "A live tree requires an image slot".into(),
                    ));
                }
                let list = serde_json::json!({"action":"background_windows","_session_id":run});
                let windows = self
                    .gateway
                    .invoke_tool(
                        &self.client_id,
                        &self.spec.name,
                        list,
                        Some(Duration::from_secs(15)),
                    )
                    .await?;
                let id = navigation::unique_app_window(&windows, &args["app"])
                    .ok_or_else(|| AppError::Validation("No unique background window. List background_windows without app to select one.".into()))?;
                args = serde_json::json!({"action":"background","operation":"tree","window_id":id,"live":true});
                previous = self
                    .navigation
                    .as_ref()
                    .map(|_| navigation::Previous::Tree(id.into()));
            }
            args["_session_id"] = Value::String(run.to_owned());
            if named || matches!(action, computer_use::Action::Background { .. }) {
                args["_bot_name"] = Value::String(crate::user_input::bot_display_name(ctx).await);
            }
        }
        let is_view_image = self.spec.name == "view_image"
            || (desktop && crate::tool_router::shows_picture(computer_use::NAME, &args));
        if is_view_image && ctx.tool_image.is_none() {
            return Err(AppError::Validation(
                "Request up to four images at a time in a native model turn".into(),
            ));
        }
        let rpc_timeout = if desktop && args["operation"] == "realtime" {
            Some(Duration::from_secs(60))
        } else if desktop {
            Some(Duration::from_secs(15))
        } else {
            self.timeout()
        };
        let batch = desktop
            && (args["action"] == "execute"
                || matches!(args["operation"].as_str(), Some("clicks" | "realtime")));
        let optional_frame = batch
            || (desktop
                && args["live"] == true
                && matches!(
                    args["operation"].as_str(),
                    Some("click" | "type" | "scroll")
                ));
        let observation =
            (self.watch && args["live"] == true && args.get("_local_navigation").is_none())
                .then(|| args["window_id"].as_u64())
                .flatten();
        let started = std::time::Instant::now();
        let mut value = self
            .gateway
            .invoke_tool(&self.client_id, &self.spec.name, args, rpc_timeout)
            .await?;
        if desktop {
            tracing::debug!(
                rpc_ms = started.elapsed().as_millis() as u64,
                batch,
                pixels = value.get(TOOL_IMAGE_FIELD).is_some(),
                "Desktop RPC"
            );
        }
        let image = if is_view_image && (!optional_frame || value.get(TOOL_IMAGE_FIELD).is_some()) {
            Some(attach_client_tool_image(ctx, &mut value)?)
        } else {
            None
        };
        if let (Some(nav), Some(previous)) = (&self.navigation, previous) {
            nav.prepare(
                ctx,
                previous,
                scroll
                    .filter(|(_, id)| value["window_id"] == *id)
                    .map(|(delta, _)| delta),
                &value,
            );
        }
        if let Some(output) = image {
            if let Some(id) = observation {
                ctx.live_window.arm(self, ctx, id, &value);
            }
            return Ok(output);
        }
        match value {
            Value::String(text) => Ok(text),
            Value::Null => Ok(String::new()),
            other => serde_json::to_string_pretty(&other)
                .map_err(|e| AppError::Agent(format!("Failed to format client tool output: {e}"))),
        }
    }
}

const MAX_CLIENT_TOOL_IMAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_CLIENT_TOOL_IMAGE_B64_LEN: usize = MAX_CLIENT_TOOL_IMAGE_BYTES.div_ceil(3) * 4;
const MAX_CLIENT_TOOL_IMAGE_SIDE: u32 = 1600;
const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF];

fn attach_client_tool_image(ctx: &ToolContext, value: &mut Value) -> Result<String> {
    let slot = ctx
        .tool_image
        .as_ref()
        .ok_or_else(|| AppError::Validation("Missing model image slot".into()))?;
    let map = value.as_object_mut().ok_or_else(|| {
        AppError::Agent("Local client view_image response missing image payload".into())
    })?;
    let raw_image = map.remove(TOOL_IMAGE_FIELD).ok_or_else(|| {
        AppError::Agent("Local client view_image response missing image payload".into())
    })?;
    let encoded: EncodedToolImage = serde_json::from_value(raw_image)
        .map_err(|e| AppError::Agent(format!("Invalid local client image payload: {e}")))?;
    let mime_type: &'static str = match encoded.mime_type.as_str() {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        other => {
            return Err(AppError::Validation(format!(
                "Unsupported local client image MIME type: {other}"
            )));
        }
    };
    if encoded.data_base64.len() > MAX_CLIENT_TOOL_IMAGE_B64_LEN {
        return Err(AppError::Validation(
            "Local client image payload exceeds 2 MiB".into(),
        ));
    }
    let bytes = STANDARD
        .decode(&encoded.data_base64)
        .map_err(|e| AppError::Validation(format!("Invalid base64 image payload: {e}")))?;
    if bytes.is_empty() || bytes.len() > MAX_CLIENT_TOOL_IMAGE_BYTES {
        return Err(AppError::Validation(
            "Local client image payload exceeds 2 MiB or is empty".into(),
        ));
    }
    if encoded.width == 0
        || encoded.height == 0
        || encoded.width > MAX_CLIENT_TOOL_IMAGE_SIDE
        || encoded.height > MAX_CLIENT_TOOL_IMAGE_SIDE
    {
        return Err(AppError::Validation(
            "Local client image dimensions must be within 1..=1600".into(),
        ));
    }
    let valid_magic = match mime_type {
        "image/png" => bytes.starts_with(PNG_MAGIC),
        "image/jpeg" => bytes.starts_with(JPEG_MAGIC),
        _ => false,
    };
    if !valid_magic {
        return Err(AppError::Validation(
            "Local client image header does not match MIME type".into(),
        ));
    }
    if mime_type == "image/png" {
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            return Err(AppError::Validation(
                "Local client PNG image is missing a valid IHDR header".into(),
            ));
        }
        let ihdr_w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let ihdr_h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if ihdr_w != encoded.width || ihdr_h != encoded.height {
            return Err(AppError::Validation(
                "Local client PNG dimensions do not match IHDR header".into(),
            ));
        }
    }
    slot.set(ToolImage {
        mime_type,
        data: bytes.into(),
        width: encoded.width,
        height: encoded.height,
    })
    .map_err(|_| AppError::Validation("Image already attached".into()))?;
    serde_json::to_string(value)
        .map_err(|e| AppError::Agent(format!("Failed to format client tool output: {e}")))
}

/// Convert a batch of `RemoteToolSpec`s into `Arc<dyn Tool>` instances bound to `client_id`.
pub fn build_client_tools(
    client_id: &str,
    specs: Vec<RemoteToolSpec>,
    gateway: SharedClientGateway,
) -> Vec<Arc<dyn Tool>> {
    specs
        .into_iter()
        .map(|spec| {
            Arc::new(RemoteClientTool::new(client_id, spec, gateway.clone())) as Arc<dyn Tool>
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_providers::{
        types::{AnthropicAuth, CliBackendKind},
        AnthropicProvider, CliHeadlessProvider, Provider,
    };
    use serde_json::json;

    struct StaticGw(Value);

    #[async_trait]
    impl ClientGateway for StaticGw {
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: Value,
            _: Option<Duration>,
        ) -> Result<Value> {
            Ok(self.0.clone())
        }
    }

    fn view_image_tool(response: Value) -> RemoteClientTool {
        RemoteClientTool::new(
            "dev-mbp",
            RemoteToolSpec {
                name: "view_image".into(),
                description: "inspect local image".into(),
                parameters: json!({"type": "object"}),
                category: Some("files".into()),
                concurrency_safe: true,
                timeout_secs: Some(45),
            },
            Arc::new(StaticGw(response)),
        )
    }

    #[tokio::test]
    async fn changed_window_evidence_is_bound_to_actor_frame_and_next_decision() {
        use rushdino_common::models::{Message, Role, ToolCall};
        use rushdino_providers::{
            types::{ChatRequest, OpenAIAuth},
            OpenAIHybridProvider,
        };
        let provider = Arc::new(Provider::OpenAI(OpenAIHybridProvider::new(
            String::new(),
            "gpt-6-luna".into(),
            OpenAIAuth::Codex {
                access_token: "mock".into(),
            },
        )));
        let ctx = ToolContext {
            run_id: Some("desktop-run".into()),
            actor_id: "main".into(),
            action_request: Some("Inspect Calculator".into()),
            desktop_turn: true,
            turn: crate::caller::TurnAuthority::Operator,
            turn_provider: Some(provider.clone()),
            ..vision_ctx()
        };
        let tool = RemoteClientTool::new(
            "mac",
            computer_use::spec(),
            Arc::new(StaticGw(json!({
                "changed":true,"elements":[],"window_id":7,"frame_id":"new",
                TOOL_IMAGE_FIELD:{"mime_type":"image/png","data_base64":STANDARD.encode(valid_png_bytes(24,16)),"width":24,"height":16}
            }))),
        );
        assert!(tool.parameters().get("x-window-watch").is_none());
        assert!(tool.execute_with_context(&ctx,json!({"action":"background","operation":"watch","window_id":7,"live":true,"frame_id":"old"})).await.is_err());
        let observed = json!({"window_id":7,"frame_id":"old","elements":[]});
        let mut assistant = Message::new("a", Role::Assistant, "");
        assistant.tool_calls = Some(vec![ToolCall {
            id: "tool".into(),
            name: "computer_use".into(),
            arguments: json!({"action":"background","operation":"tree","window_id":7,"live":true}),
        }]);
        let mut result = Message::new("tool", Role::Tool, observed.to_string());
        result.tool_image = Some(ToolImage {
            mime_type: "image/png",
            data: valid_png_bytes(24, 16).into(),
            width: 24,
            height: 16,
        });
        let mut req = ChatRequest {
            messages: vec![assistant, result],
            ..Default::default()
        };
        let mut other = ctx.clone();
        other.actor_id = "other".into();
        ctx.live_window.arm(&tool, &ctx, 7, &observed);
        assert!(ctx.live_window.take(&other, &req, &provider).is_none());
        ctx.live_window.arm(&tool, &ctx, 7, &observed);
        let mut feed = ctx.live_window.take(&ctx, &req, &provider).unwrap();
        assert!(ctx.live_window.take(&ctx, &req, &provider).is_none());
        let (meta, _) = feed.poll().await.unwrap().unwrap();
        assert!(!meta.contains("base64"));
        ctx.live_window.apply(&mut req.messages);
        assert_eq!(
            serde_json::from_str::<Value>(&req.messages[1].content).unwrap()["frame_id"],
            "new"
        );
        let args = json!({"action":"background","operation":"click","live":true,"window_id":7,"frame_id":"new"});
        assert!(matches!(
            ctx.live_window.review_image(&ctx, &args),
            Some((_, true))
        ));
        assert!(ctx.live_window.review_image(&ctx, &args).is_none());
    }

    fn vision_provider() -> Arc<Provider> {
        Arc::new(Provider::Anthropic(AnthropicProvider::new(
            "test".into(),
            AnthropicAuth::ApiKey {
                api_key: "mock".into(),
            },
        )))
    }

    fn vision_ctx() -> ToolContext {
        ToolContext {
            turn: crate::caller::TurnAuthority::Agent,
            turn_provider: Some(vision_provider()),
            tool_image: Some(Arc::default()),
            ..Default::default()
        }
    }

    fn valid_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = PNG_MAGIC.to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
        bytes
    }

    #[test]
    fn realtime_menu_is_stable_for_direct_operator_turns_only() {
        use crate::{engine::context::tools::preview, tool_registry::SessionToolContext};
        let tool = RemoteClientTool::new(
            "mac",
            computer_use::realtime_spec(),
            Arc::new(StaticGw(Value::Null)),
        );
        let session = SessionToolContext::new(vec![Arc::new(tool)]);
        let mut ctx = ToolContext {
            desktop_turn: true,
            actor_id: "main".into(),
            turn: crate::caller::TurnAuthority::Operator,
            run_id: Some("first".into()),
            ..vision_ctx()
        };
        let defs = preview(&session, &ctx);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].description.matches("operation=realtime").count(), 1);
        assert!(defs[0].parameters.get("x-realtime-goal").is_none());
        ctx.actor_id = "peer".into();
        ctx.run_id = Some("second".into());
        ctx.action_request = Some("private goal".into());
        assert_eq!(json!(defs), json!(preview(&session, &ctx)));
        ctx.delegation_depth = 1;
        assert!(preview(&session, &ctx).is_empty());
    }

    #[tokio::test]
    async fn computer_control_is_scoped_to_an_operator_run_and_uses_trusted_session() {
        struct Loopback;
        #[async_trait]
        impl ClientGateway for Loopback {
            async fn invoke_tool(
                &self,
                device: &str,
                name: &str,
                args: Value,
                _: Option<Duration>,
            ) -> Result<Value> {
                assert_eq!(device, "mac");
                assert_eq!(name, "computer_use");
                assert_eq!(
                    args,
                    json!({"action":"cursor_position","_session_id":"run"})
                );
                Ok(json!({"x":1,"y":2}))
            }
        }
        let tool = RemoteClientTool::new("mac", computer_use::spec(), Arc::new(Loopback));
        let mut ctx = vision_ctx();
        ctx.run_id = Some("run".into());
        ctx.desktop_turn = true;
        ctx.turn = crate::caller::TurnAuthority::Operator;
        let cmd = json!({"action":"cursor_position"});
        assert!(tool.offered(&ctx));
        let result = tool.execute_with_context(&ctx, cmd.clone()).await.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&result).unwrap(),
            json!({"x":1,"y":2})
        );
        assert!(tool
            .execute_with_context(
                &ctx,
                json!({"action":"cursor_position","_session_id":"other"})
            )
            .await
            .is_err());
        ctx.read_only = true;
        assert!(!tool.offered(&ctx));
        ctx.read_only = false;
        ctx.delegation_depth = 1;
        assert!(!tool.offered(&ctx));
        ctx.delegation_depth = 0;
        ctx.channel_group = true;
        assert!(tool.execute_with_context(&ctx, cmd).await.is_err());
        ctx.channel_group = false;
        ctx.turn = crate::caller::TurnAuthority::Background;
        assert!(!tool.offered(&ctx));
    }

    #[tokio::test]
    async fn computer_review_checks_the_whole_batch_once_and_preserves_optional_pixels() {
        use axum::{routing::post, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().fallback(post(move |Json(body):Json<Value>| {
            let body=body.to_string();
            let verdict=if body.contains("forbidden") {"DENY unsafe"} else if body.contains("ALLOW_SCROLL") {"ALLOW_SCROLL 100"} else {"ALLOW"};
            count.fetch_add(1,Ordering::Relaxed);
            async move {
                let delta=json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":verdict}});
                ([("content-type","text/event-stream")],format!("data: {delta}\n\ndata: {{\"type\":\"message_stop\"}}\n\n"))
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let provider = AnthropicProvider::new(
            "test".into(),
            AnthropicAuth::ApiKey {
                api_key: "mock".into(),
            },
        )
        .with_base_url(Some(format!("http://{address}")));
        let mut ctx = ToolContext {
            desktop_turn: true,
            turn: crate::caller::TurnAuthority::Operator,
            run_id: Some("screen-test".into()),
            turn_provider: Some(Arc::new(Provider::Anthropic(provider))),
            action_request: Some("Fill in the example field".into()),
            ..vision_ctx()
        };
        struct ScreenGateway(Value);
        #[async_trait]
        impl ClientGateway for ScreenGateway {
            async fn invoke_tool(
                &self,
                _: &str,
                _: &str,
                args: Value,
                _: Option<Duration>,
            ) -> Result<Value> {
                assert_eq!(args["_session_id"], "screen-test");
                if args["action"] == "background_windows" {
                    assert_eq!(
                        args,
                        json!({"action":"background_windows","_session_id":"screen-test"})
                    );
                    return Ok(json!({"windows":[{"app":"Calculator","window_id":7}]}));
                }
                if args["action"] == "background" {
                    assert_eq!(args["_bot_name"], "reviewer");
                    if args["operation"] == "realtime" {
                        assert_eq!(
                            args["text"],
                            "Share Calculator with ChatGPT in realtime to calculate 12"
                        );
                        assert!(args.get("_local_navigation").is_none());
                    }
                } else {
                    assert!(args.get("_bot_name").is_none());
                }
                Ok(self.0.clone())
            }
        }
        ctx.actor_id = "reviewer".into();
        let png = valid_png_bytes(24, 16);
        let tool = RemoteClientTool::new(
            "mac",
            computer_use::spec(),
            Arc::new(ScreenGateway(json!({
                "x":-48,"y":0,"width":48,"height":32,"image_width":24,"image_height":16,
                TOOL_IMAGE_FIELD:{"mime_type":"image/png","data_base64":STANDARD.encode(&png),"width":24,"height":16}
            }))),
        );
        let batch = json!({"action":"execute","actions":[{"action":"click","x":1,"y":2},{"action":"type","text":"demo"}]});
        for args in [
            json!({"action":"screenshot"}),
            json!({"action":"background","operation":"screenshot","window_id":7}),
            json!({"action":"background","operation":"tree","window_id":7,"live":true}),
            json!({"action":"background","operation":"scroll","window_id":7,"live":true,"delta_y":10,"x":4,"y":5,"frame_id":"f-1"}),
            batch.clone(),
        ] {
            ctx.tool_image = Some(Arc::default());
            let output = tool.execute_with_context(&ctx, args).await.unwrap();
            let meta: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(meta["x"], -48);
            assert_eq!(meta["image_width"], 24);
            assert!(meta.get(TOOL_IMAGE_FIELD).is_none());
            assert_eq!(
                &ctx.tool_image.as_ref().unwrap().get().unwrap().data[..],
                png
            );
        }
        assert_eq!(calls.load(Ordering::Relaxed), 5);
        let unchanged = RemoteClientTool::new(
            "mac",
            computer_use::spec(),
            Arc::new(StaticGw(json!({"changed":false,"completed":2}))),
        );
        ctx.tool_image = Some(Arc::default());
        let output = unchanged
            .execute_with_context(&ctx, batch.clone())
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&output).unwrap()["changed"],
            false
        );
        assert!(ctx.tool_image.as_ref().unwrap().get().is_none());
        let legacy = RemoteClientTool::new(
            "mac",
            computer_use::background_spec(),
            Arc::new(StaticGw(Value::Null)),
        );
        assert!(legacy.parameters()["properties"].get("live").is_none());
        assert!(!legacy.description().contains("live=true"));
        assert!(tool.description().contains("copy frame_id"));
        let scroll = json!({"action":"background","operation":"scroll","window_id":7,"live":true,"delta_y":10,"x":4,"y":5,"frame_id":"f-1"});
        assert!(legacy
            .execute_with_context(&ctx, scroll.clone())
            .await
            .is_err());
        unchanged.execute_with_context(&ctx, scroll).await.unwrap();
        assert!(ctx.tool_image.as_ref().unwrap().get().is_none());
        assert_eq!(calls.load(Ordering::Relaxed), 7);
        let nav = RemoteClientTool::new(
            "mac",
            computer_use::spec(),
            Arc::new(StaticGw(json!({"window_id":7,"frame_id":"new","ok":true}))),
        );
        assert!(nav.parameters().get("x-local-navigation").is_none());
        let insert = json!({"action":"background","operation":"type","window_id":7,"live":true,"x":3,"y":4,"text":"note","frame_id":"old"});
        let scroll = json!({"action":"background","operation":"scroll","window_id":7,"live":true,"x":3,"y":4,"delta_y":100,"frame_id":"new"});
        for (field, other) in [
            ("window_id", json!(8)),
            ("frame_id", json!("old")),
            ("delta_y", json!(-100)),
            ("delta_y", json!(10)),
        ] {
            nav.execute_with_context(&ctx, insert.clone())
                .await
                .unwrap();
            let before = calls.load(Ordering::Relaxed);
            let mut changed = scroll.clone();
            changed[field] = other;
            nav.execute_with_context(&ctx, changed).await.unwrap();
            assert_eq!(calls.load(Ordering::Relaxed), before + 1);
        }
        nav.execute_with_context(&ctx, insert).await.unwrap();
        let before = calls.load(Ordering::Relaxed);
        nav.execute_with_context(&ctx, scroll.clone())
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), before);
        nav.execute_with_context(&ctx, scroll).await.unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), before + 1);

        let before = calls.load(Ordering::Relaxed);
        let state = nav.navigation.as_ref().unwrap();
        state.prepare(
            &ctx,
            navigation::Previous::Listed,
            None,
            &json!({"windows":[{"window_id":7}]}),
        );
        tokio::time::timeout(Duration::from_secs(3), async {
            while calls.load(Ordering::Relaxed) == before {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let decision = state
            .decide(
                &ctx,
                &json!({"action":"background","operation":"tree","window_id":7,"live":true}),
                false,
            )
            .await;
        assert_eq!(decision.verdict, crate::boundary_review::Review::Allow);
        assert_eq!(calls.load(Ordering::Relaxed), before + 1);
        let sequence = json!({"action":"background","operation":"clicks","window_id":7,"live":true,"frame_id":"f-1","labels":["1","2","Add","3","4","Equals"]});
        let old_live = RemoteClientTool::new(
            "mac",
            computer_use::live_spec(),
            Arc::new(StaticGw(Value::Null)),
        );
        assert!(old_live.parameters()["properties"].get("labels").is_none());
        assert!(!old_live.description().contains("operation=clicks"));
        assert!(old_live
            .execute_with_context(&ctx, sequence.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("Update"));
        assert_eq!(calls.load(Ordering::Relaxed), before + 1);
        ctx.tool_image = Some(Arc::default());
        tool.execute_with_context(&ctx, sequence.clone())
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), before + 2);
        let mut unsafe_sequence = sequence;
        unsafe_sequence["labels"][4] = json!("forbidden");
        assert!(tool
            .execute_with_context(&ctx, unsafe_sequence)
            .await
            .unwrap_err()
            .to_string()
            .contains("unsafe"));
        assert_eq!(calls.load(Ordering::Relaxed), before + 3);
        let lookup = json!({"action":"background_windows","app":"Calculator"});
        assert!(crate::tool_router::shows_picture(
            computer_use::NAME,
            &lookup
        ));
        assert!(tool
            .execute_with_context(&ctx, lookup.clone())
            .await
            .is_err());
        ctx.action_request = Some("Read Calculator".into());
        ctx.tool_image = Some(Arc::default());
        assert!(legacy
            .execute_with_context(&ctx, lookup.clone())
            .await
            .is_err());
        let count = calls.load(Ordering::Relaxed);
        let mut lookup = lookup;
        lookup["live"] = json!(false);
        assert!(tool
            .execute_with_context(&ctx, lookup.clone())
            .await
            .is_err());
        lookup["live"] = json!(true);
        tool.execute_with_context(&ctx, lookup).await.unwrap();
        assert!(ctx.tool_image.as_ref().unwrap().get().is_some());
        assert_eq!(calls.load(Ordering::Relaxed), count + 1);
        let live = RemoteClientTool::new(
            "mac",
            computer_use::realtime_spec(),
            Arc::new(ScreenGateway(json!({"ok":true}))),
        );
        ctx.action_request =
            Some("Share Calculator with ChatGPT in realtime to calculate 12".into());
        let mut realtime = json!({"action":"background","operation":"realtime","window_id":7,"frame_id":"live","live":true,"labels":["1","2"]});
        assert!(tool
            .execute_with_context(&ctx, realtime.clone())
            .await
            .is_err());
        ctx.tool_image = Some(Arc::default());
        live.execute_with_context(&ctx, realtime.clone())
            .await
            .unwrap();
        let ordered = RemoteClientTool::new(
            "mac",
            computer_use::ordered_realtime_spec(),
            Arc::new(ScreenGateway(json!({"ok":true}))),
        );
        ordered
            .execute_with_context(&ctx, realtime.clone())
            .await
            .unwrap();
        realtime.as_object_mut().unwrap().remove("labels");
        assert!(ordered
            .execute_with_context(&ctx, realtime.clone())
            .await
            .is_err());
        assert!(!ordered.description().contains("omit labels"));
        let before_goal = calls.load(Ordering::Relaxed);
        live.execute_with_context(&ctx, realtime.clone())
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), before_goal + 1);
        ctx.action_request = Some("forbidden".into());
        assert!(live
            .execute_with_context(&ctx, realtime.clone())
            .await
            .unwrap_err()
            .to_string()
            .contains("unsafe"));
        ctx.action_request = None;
        assert!(live
            .execute_with_context(&ctx, realtime.clone())
            .await
            .is_err());
        ctx.action_request = Some("Fill in the example field".into());
        realtime["text"] = json!("untrusted");
        assert!(live.execute_with_context(&ctx, realtime).await.is_err());
        let before_denial = calls.load(Ordering::Relaxed);
        let mut denied = batch.clone();
        denied["actions"][1]["text"] = json!("forbidden");
        assert!(unchanged
            .execute_with_context(&ctx, denied)
            .await
            .unwrap_err()
            .to_string()
            .contains("unsafe"));
        ctx.action_request = None;
        assert!(unchanged
            .execute_with_context(&ctx, batch.clone())
            .await
            .is_err());
        let legacy = RemoteClientTool::new(
            "mac",
            computer_use::supported_spec(false),
            Arc::new(StaticGw(json!({}))),
        );
        assert!(legacy.parameters()["properties"]["actions"].is_null());
        assert!(legacy
            .execute_with_context(&ctx, batch)
            .await
            .unwrap_err()
            .to_string()
            .contains("Update"));
        let extended = RemoteClientTool::new(
            "mac",
            computer_use::supported_spec(true),
            Arc::new(StaticGw(json!({}))),
        );
        assert!(extended.parameters()["properties"]["actions"].is_object());
        assert!(extended.parameters()["properties"]["operation"].is_null());
        for args in [
            json!({"action":"background_windows"}),
            json!({"action":"background","operation":"tree","window_id":7}),
        ] {
            assert!(extended
                .execute_with_context(&ctx, args)
                .await
                .unwrap_err()
                .to_string()
                .contains("Update"));
        }
        assert_eq!(calls.load(Ordering::Relaxed), before_denial + 1);
        server.abort();
    }

    #[tokio::test]
    async fn view_image_attaches_pixels_and_strips_encoded_payload_from_text() {
        let png = valid_png_bytes(64, 32);
        let b64 = STANDARD.encode(&png);
        let tool = view_image_tool(json!({
            "attached": true,
            "width": 64,
            "height": 32,
            "format": "image/png",
            "bytes": png.len(),
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/png",
                "width": 64,
                "height": 32,
                "data_base64": b64,
            }
        }));
        let ctx = vision_ctx();
        assert!(tool.offered(&ctx));
        assert!(tool.returns_outside_content(&json!({})));

        let text = tool
            .execute_with_context(&ctx, json!({"path": "~/shot.png"}))
            .await
            .unwrap();
        assert!(!text.contains(TOOL_IMAGE_FIELD), "{text}");
        assert!(!text.contains(&b64), "{text}");
        let meta: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(meta["attached"], true);
        assert_eq!(meta["width"], 64);

        let attached = ctx.tool_image.as_ref().unwrap().get().unwrap();
        assert_eq!(attached.mime_type, "image/png");
        assert_eq!(attached.width, 64);
        assert_eq!(attached.height, 32);
        assert_eq!(&*attached.data, png.as_slice());
    }

    #[test]
    fn view_image_offered_requires_provider_with_tool_images() {
        let tool = view_image_tool(json!({}));
        let mut ctx = vision_ctx();
        assert!(tool.offered(&ctx));

        ctx.turn_provider = None;
        assert!(!tool.offered(&ctx));

        ctx.turn_provider = Some(Arc::new(Provider::CliHeadless(CliHeadlessProvider::new(
            CliBackendKind::Antigravity,
            "/usr/bin/true".into(),
            "/tmp".into(),
            "mock".into(),
        ))));
        assert!(!tool.offered(&ctx));
    }

    #[tokio::test]
    async fn view_image_rejects_missing_slot_bad_mime_bad_magic_and_oversized_payload() {
        let png = valid_png_bytes(10, 10);
        let tool = view_image_tool(json!({
            "attached": true,
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/png",
                "width": 10,
                "height": 10,
                "data_base64": STANDARD.encode(&png),
            }
        }));
        let mut no_slot = vision_ctx();
        no_slot.tool_image = None;
        assert!(tool
            .execute_with_context(&no_slot, json!({"path": "~/a.png"}))
            .await
            .is_err());

        let missing_payload = view_image_tool(json!({ "attached": true }));
        assert!(missing_payload
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());

        let bad_mime = view_image_tool(json!({
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/svg+xml",
                "width": 10,
                "height": 10,
                "data_base64": STANDARD.encode(&png),
            }
        }));
        assert!(bad_mime
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());

        let bad_magic = view_image_tool(json!({
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/png",
                "width": 10,
                "height": 10,
                "data_base64": STANDARD.encode(b"not-a-png"),
            }
        }));
        assert!(bad_magic
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());

        let bad_dims = view_image_tool(json!({
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/png",
                "width": 99,
                "height": 10,
                "data_base64": STANDARD.encode(&png),
            }
        }));
        assert!(bad_dims
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());

        let too_big_b64 = view_image_tool(json!({
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/jpeg",
                "width": 10,
                "height": 10,
                "data_base64": "A".repeat(MAX_CLIENT_TOOL_IMAGE_B64_LEN + 4),
            }
        }));
        assert!(too_big_b64
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());

        let oversized = vec![0xFFu8; MAX_CLIENT_TOOL_IMAGE_BYTES + 1];
        let too_big = view_image_tool(json!({
            TOOL_IMAGE_FIELD: {
                "mime_type": "image/jpeg",
                "width": 10,
                "height": 10,
                "data_base64": STANDARD.encode(&oversized),
            }
        }));
        assert!(too_big
            .execute_with_context(&vision_ctx(), json!({"path": "~/a.png"}))
            .await
            .is_err());
    }
}
