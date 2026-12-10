use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::{
    caller::Caller,
    images::{ImageGenerator, ImageRequest},
    tool_contract::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageProviderArg {
    Auto,
    Codex,
    Antigravity,
    Gemini,
}

impl ImageProviderArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Gemini => "gemini",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub enum ImageResolutionArg {
    #[serde(rename = "1K")]
    Res1K,
    #[serde(rename = "2K")]
    Res2K,
    #[serde(rename = "4K")]
    Res4K,
}

impl ImageResolutionArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Res1K => "1K",
            Self::Res2K => "2K",
            Self::Res4K => "4K",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub enum ImageAspectRatioArg {
    #[serde(rename = "1:1")]
    R1x1,
    #[serde(rename = "2:3")]
    R2x3,
    #[serde(rename = "3:2")]
    R3x2,
    #[serde(rename = "3:4")]
    R3x4,
    #[serde(rename = "4:3")]
    R4x3,
    #[serde(rename = "4:5")]
    R4x5,
    #[serde(rename = "5:4")]
    R5x4,
    #[serde(rename = "9:16")]
    R9x16,
    #[serde(rename = "16:9")]
    R16x9,
    #[serde(rename = "21:9")]
    R21x9,
}

impl ImageAspectRatioArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::R1x1 => "1:1",
            Self::R2x3 => "2:3",
            Self::R3x2 => "3:2",
            Self::R3x4 => "3:4",
            Self::R4x3 => "4:3",
            Self::R4x5 => "4:5",
            Self::R5x4 => "5:4",
            Self::R9x16 => "9:16",
            Self::R16x9 => "16:9",
            Self::R21x9 => "21:9",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct GenerateImageArgs {
    /// Complete visual description of the image
    pub prompt: String,
    /// Descriptive ASCII snake_case output filename without extension
    pub name: String,
    /// Backend selection: auto (default), codex, antigravity, or gemini
    pub provider: Option<ImageProviderArg>,
    /// Target resolution: 1K (default), 2K, or 4K
    pub resolution: Option<ImageResolutionArg>,
    /// Optional aspect ratio
    pub aspect_ratio: Option<ImageAspectRatioArg>,
}

/// In-process image generation tool backed directly by `ImageGenerator`.
pub struct GenerateImageTool {
    images: Arc<ImageGenerator>,
}

impl GenerateImageTool {
    pub fn new(images: Arc<ImageGenerator>) -> Self {
        Self { images }
    }
}

#[async_trait]
impl TypedTool for GenerateImageTool {
    type Args = GenerateImageArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "generate_image"
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("Generate or edit images directly with `generate_image`.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("generate_image", ToolCategory::Registered)
            .with_timeout(Duration::from_secs(240))
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::Conversation
    }

    fn description(&self) -> &str {
        "Generate one PNG image in the current Space, in your workspace for an outside channel, or under documents/images otherwise, from a visual prompt. Omit `provider` \
         (auto) to try Codex, then Antigravity, then Gemini, stopping at the first image; a \
         named backend never falls back. Keep the user's subject, style and any exact text. \
         One call per image; on failure report it instead of retrying. Show the returned \
         image to the user: on Telegram, pass its `path` to channel_send as a photo; in RushDino show the returned `path`."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if ctx.turn == crate::caller::Turn::Background {
            return Err(rushdino_common::AppError::Refused {
                kind: rushdino_common::error::RefusalKind::Forbidden,
                code: crate::caller::READ_ONLY,
                message: "background sessions cannot generate images".into(),
            });
        }
        let caller = Caller::from_context(ctx);
        if ctx.workspace_fenced && caller.is_none() {
            return Err(rushdino_common::AppError::Validation(
                "Space caller is missing".into(),
            ));
        }
        let generated = self
            .images
            .generate(
                ImageRequest {
                    prompt: args.prompt,
                    name: args.name,
                    provider: args.provider.map(|p| p.as_str().to_owned()),
                    resolution: args.resolution.map(|r| r.as_str().to_owned()),
                    aspect_ratio: args.aspect_ratio.map(|a| a.as_str().to_owned()),
                },
                caller.as_ref(),
            )
            .await?;

        if ctx.delegation_depth == 0
            && ctx.channel_receipt_id.is_some()
            && crate::channel_turn::channel_of_context(ctx).is_some()
        {
            if let Some(images) = &ctx.generated_channel_images {
                images.record(generated.path.clone(), generated.digest);
            }
        }
        Ok(json!(generated))
    }
}
