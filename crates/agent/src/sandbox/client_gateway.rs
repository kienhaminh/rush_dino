//! `ClientGateway` trait and `RemoteClientTool` adapter.
//!
//! When a Local Client connects over WSS/RPC and advertises its `RemoteToolSpec`s,
//! the server's `AxumClientGateway` wraps each spec in a `RemoteClientTool` and
//! registers it into `ToolRegistry` under `ToolSource::Client(client_id)`.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
pub use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
use rushdino_client_rpc::{EncodedToolImage, TOOL_IMAGE_FIELD};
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

/// A `Tool` backed by a connected Local Client over `ClientGateway`.
pub struct RemoteClientTool {
    client_id: String,
    spec: RemoteToolSpec,
    gateway: SharedClientGateway,
}

impl RemoteClientTool {
    pub fn new(
        client_id: impl Into<String>,
        spec: RemoteToolSpec,
        gateway: SharedClientGateway,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            spec,
            gateway,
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
        let vision_ok = self.spec.name != "view_image"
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
        self.spec.name == "view_image"
    }

    fn concurrency_safe(&self) -> bool {
        self.spec.concurrency_safe
    }

    fn timeout(&self) -> Option<Duration> {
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
        let is_view_image = self.spec.name == "view_image";
        if is_view_image && ctx.tool_image.is_none() {
            return Err(AppError::Validation(
                "Request up to four images at a time in a native model turn".into(),
            ));
        }
        let mut value = self
            .gateway
            .invoke_tool(&self.client_id, &self.spec.name, args, self.timeout())
            .await?;
        if is_view_image {
            return attach_client_tool_image(ctx, &mut value);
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
