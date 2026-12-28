//! Visual input for the current tool round. Only metadata crosses the text boundary.
use std::{io::Read, path::PathBuf};

use async_trait::async_trait;
use rushdino_agent::{
    caller::TurnAuthority, channel_turn::channel_of_context, tools::file_read::visual_input_path,
    ToolCategory, ToolContext, ToolMetadata, TypedTool,
};
use rushdino_common::{models::ToolImage, AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::media_extract::{
    self, FrameSheet, MediaKind, MAX_IMAGE_FILE, MAX_PDF_FILE, MAX_VIDEO_FILE,
};

fn can_view(ctx: &ToolContext) -> bool {
    ctx.turn != TurnAuthority::Background
        && ctx.telegram_card_dm_id.is_none()
        && channel_of_context(ctx).is_none()
        && ctx
            .turn_provider
            .as_deref()
            .is_some_and(|p| p.supports_tool_images())
}

fn check_slot(ctx: &ToolContext) -> Result<()> {
    if !can_view(ctx) {
        return Err(AppError::Validation(
            "Visual input is unavailable on this turn or transport".into(),
        ));
    }
    if ctx.tool_image.is_none() {
        return Err(AppError::Validation(
            "Request up to four images at a time in a native model turn".into(),
        ));
    }
    Ok(())
}

pub(super) struct ViewImage(pub PathBuf);
pub(super) struct RenderPreview(pub PathBuf);

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ImageArgs {
    /// Local file on the server, absolute or relative to your workspace.
    path: String,
    /// Optional 1-based page number when visually inspecting a PDF file.
    #[schemars(range(min = 1))]
    page: Option<u32>,
    /// Optional timestamp in seconds when extracting a frame from a video file.
    frame_sec: Option<f64>,
    /// Video timestamps in seconds for one contact sheet, in order. Omit frame_sec.
    #[schemars(length(min = 1, max = 12))]
    frame_times: Option<Vec<f64>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewArgs {
    /// Local HTML file on the server. Relative assets must be below its directory.
    path: String,
    /// CSS viewport width, default 1440.
    #[schemars(range(min = 240, max = 2560))]
    width: Option<u32>,
    /// CSS viewport height, default 950.
    #[schemars(range(min = 240, max = 2560))]
    height: Option<u32>,
}

#[async_trait]
impl TypedTool for ViewImage {
    type Args = ImageArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::VIEW_IMAGE;
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Files)
    }
    fn offered(&self, ctx: &ToolContext) -> bool {
        can_view(ctx)
    }
    fn returns_outside_content(&self, _: &Value) -> bool {
        true
    }

    async fn call(&self, ctx: &ToolContext, args: ImageArgs) -> Result<Value> {
        check_slot(ctx)?;
        let path = visual_input_path(ctx, &self.0, &args.path)?;
        let sheet = FrameSheet::requested(args.frame_sec, args.frame_times.as_deref())?;
        let read_path = path.clone();
        let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            if !read_path.symlink_metadata()?.is_file() {
                return Err(AppError::Validation("Expected a regular media file".into()));
            }
            let mut data = Vec::new();
            std::fs::File::open(&read_path)?
                .take((MAX_VIDEO_FILE + 1) as u64)
                .read_to_end(&mut data)?;
            if data.len() > MAX_VIDEO_FILE {
                return Err(AppError::Validation("Media file exceeds 50 MiB".into()));
            }
            Ok(data)
        })
        .await
        .map_err(|e| AppError::Agent(format!("Image worker failed: {e}")))??;

        let name = path.file_name().and_then(|s| s.to_str());
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let head = &bytes[..bytes.len().min(8192)];
        let kind = media_extract::classify_bytes_and_name(head, None, name);
        if sheet.is_some() && kind != MediaKind::Video {
            return Err(AppError::Validation("frame_times requires a video.".into()));
        }
        match kind {
            MediaKind::Image => {
                if bytes.len() > MAX_IMAGE_FILE {
                    return Err(AppError::Validation("Image exceeds 16 MiB".into()));
                }
                attach(ctx, move || Ok(bytes)).await
            }
            MediaKind::Pdf => {
                if bytes.len() > MAX_PDF_FILE {
                    return Err(AppError::Validation("PDF exceeds 32 MiB".into()));
                }
                let page = args.page.unwrap_or(1);
                let png = media_extract::render_pdf_page_png(&bytes, page)
                    .await
                    .map_err(|err| AppError::Validation(err.to_owned()))?;
                let mut result = attach(ctx, move || Ok(png)).await?;
                result["mediaKind"] = json!("pdf");
                result["page"] = json!(page);
                Ok(result)
            }
            MediaKind::Video => {
                let metadata = media_extract::probe_media(&bytes, &ext).await;
                let mut result = if let Some(sheet) = sheet {
                    attach_video_sheet(ctx, &bytes, sheet).await?
                } else {
                    let (png, frame_sec) =
                        media_extract::extract_video_frame_png(&bytes, args.frame_sec)
                            .await
                            .map_err(|err| AppError::Validation(err.to_owned()))?;
                    let mut result = attach(ctx, move || Ok(png)).await?;
                    result["frameSec"] = json!(frame_sec);
                    result
                };
                result["mediaKind"] = json!("video");
                if let Some(meta) = metadata {
                    result["metadata"] = meta;
                }
                Ok(result)
            }
            _ => Err(AppError::Validation(
                "Expected PNG, JPEG, WebP, GIF, PDF, or video file".into(),
            )),
        }
    }
}

#[async_trait]
impl TypedTool for RenderPreview {
    type Args = PreviewArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::PREVIEW_HTML;
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Web)
    }
    fn offered(&self, ctx: &ToolContext) -> bool {
        can_view(ctx)
    }
    fn returns_outside_content(&self, _: &Value) -> bool {
        true
    }

    async fn call(&self, ctx: &ToolContext, args: PreviewArgs) -> Result<Value> {
        check_slot(ctx)?;
        let path = visual_input_path(ctx, &self.0, &args.path)?;
        let width = args.width.unwrap_or(1440);
        let height = args.height.unwrap_or(950);
        if ![width, height].iter().all(|v| (240..=2560).contains(v)) {
            return Err(AppError::Validation(
                "Viewport sides must be 240–2560 pixels".into(),
            ));
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if !(ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
            || path.metadata()?.len() > MAX_IMAGE_FILE as u64
        {
            return Err(AppError::Validation(
                "Expected a local HTML file up to 16 MiB".into(),
            ));
        }
        let png = super::preview_render::render(&path, width, height).await?;
        let mut result = attach(ctx, move || Ok(png)).await?;
        result["viewport"] = json!({"width":width, "height":height, "scripts":false});
        Ok(result)
    }
}

pub(super) async fn attach_file(ctx: &ToolContext, path: PathBuf) -> Result<Value> {
    check_slot(ctx)?;
    attach(ctx, move || {
        if !path.symlink_metadata()?.is_file() {
            return Err(AppError::Validation("Expected a regular image file".into()));
        }
        let mut data = Vec::new();
        std::fs::File::open(path)?
            .take((MAX_IMAGE_FILE + 1) as u64)
            .read_to_end(&mut data)?;
        Ok(data)
    })
    .await
}

pub(super) async fn attach(
    ctx: &ToolContext,
    read: impl FnOnce() -> Result<Vec<u8>> + Send + 'static,
) -> Result<Value> {
    let image = tokio::task::spawn_blocking(move || media_extract::prepare_tool_image(read()?))
        .await
        .map_err(|e| AppError::Agent(format!("Image worker failed: {e}")))??;
    attach_image(ctx, image)
}

pub(super) async fn attach_video_sheet(
    ctx: &ToolContext,
    bytes: &[u8],
    sheet: FrameSheet<'_>,
) -> Result<Value> {
    let mut result = attach_image(ctx, sheet.render(bytes).await?)?;
    result["times"] = json!(sheet.times);
    result["columns"] = json!(sheet.columns);
    Ok(result)
}

fn attach_image(ctx: &ToolContext, image: ToolImage) -> Result<Value> {
    let slot = ctx
        .tool_image
        .as_ref()
        .ok_or_else(|| AppError::Validation("Missing model image slot".into()))?;
    let metadata = json!({"attached":true,"width":image.width,"height":image.height,"format":image.mime_type,"bytes":image.data.len()});
    slot.set(image)
        .map_err(|_| AppError::Validation("Image already attached".into()))?;
    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_providers::{types::AnthropicAuth, AnthropicProvider, Provider};
    use std::sync::Arc;

    fn context(root: &std::path::Path) -> ToolContext {
        ToolContext {
            turn: TurnAuthority::Operator,
            turn_provider: Some(Arc::new(Provider::Anthropic(AnthropicProvider::new(
                "test".into(),
                AnthropicAuth::ApiKey {
                    api_key: "mock".into(),
                },
            )))),
            workspace_override: Some(root.to_owned()),
            space_binding: rushdino_agent::SpaceBinding::legacy_pinned("m-vision", root),
            tool_image: Some(Arc::default()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn pixels_are_reencoded_bounded_and_kept_out_of_tool_text() {
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let tool = ViewImage(home.path().to_owned());
        let path = home.path().join("sample.webp");
        image::RgbImage::from_pixel(3200, 240, image::Rgb([12, 90, 175]))
            .save(path)
            .unwrap();
        let v = tool
            .call(
                &ctx,
                ImageArgs {
                    path: "sample.webp".into(),
                    page: None,
                    frame_sec: None,
                    frame_times: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(v["attached"], true);
        assert_eq!(v["width"], 1600);
        assert_eq!(v["height"], 120);
        assert!(v.to_string().len() < 160);
        let pixels = ctx.tool_image.as_ref().unwrap().get().unwrap();
        assert_eq!(
            image::load_from_memory(&pixels.data)
                .unwrap()
                .to_rgb8()
                .get_pixel(50, 50)
                .0,
            [12, 90, 175]
        );
        assert!(media_extract::prepare_tool_image(b"not an image".to_vec()).is_err());
        assert!(media_extract::prepare_tool_image(vec![0; MAX_IMAGE_FILE + 1]).is_err());
    }

    #[tokio::test]
    async fn video_sheet_preserves_requested_order_and_does_not_replace_missing_frames() {
        let Some(bytes) = media_extract::tests::video_sample() else {
            return;
        };
        let home = tempfile::tempdir().unwrap();
        let ctx = context(home.path());
        let tool = ViewImage(home.path().to_owned());
        std::fs::write(home.path().join("sample.mp4"), bytes).unwrap();
        let frames = |times: Vec<f64>| ImageArgs {
            path: "sample.mp4".into(),
            page: None,
            frame_sec: None,
            frame_times: Some(times),
        };
        let failure = tool.call(&ctx, frames(vec![1.5, 9.0])).await.unwrap_err();
        assert!(failure.to_string().contains("9s"));
        assert!(ctx.tool_image.as_ref().unwrap().get().is_none());

        let result = tool.call(&ctx, frames(vec![1.5, 0.25, 1.5])).await.unwrap();
        assert_eq!(result["times"], json!([1.5, 0.25, 1.5]));
        assert_eq!(result["columns"], 2);
        assert_eq!(result["metadata"]["durationSeconds"], 2.0);
        assert_eq!(result["attached"], true);
        assert!(result.to_string().len() < 512);
        let pixels = ctx.tool_image.as_ref().unwrap().get().unwrap();
        let sheet = image::load_from_memory(&pixels.data).unwrap().to_rgb8();
        assert!(sheet.get_pixel(100, 90)[2] > 180);
        assert!(sheet.get_pixel(420, 90)[0] > 180);
        assert!(sheet.get_pixel(100, 270)[2] > 180);

        let single = ImageArgs {
            frame_sec: Some(9.0),
            frame_times: None,
            ..frames(vec![])
        };
        let fallback = tool.call(&context(home.path()), single).await.unwrap();
        assert_eq!(fallback["frameSec"], 0.0);
        assert_eq!(fallback["attached"], true);
    }

    #[tokio::test]
    async fn visual_tools_reject_unsupported_turns_and_paths_outside_a_space() {
        let home = tempfile::tempdir().unwrap();
        let space = home.path().join("space");
        std::fs::create_dir(&space).unwrap();
        let mut ctx = context(&space);
        let outside = home.path().join("notes.png");
        image::RgbImage::new(1, 1).save(&outside).unwrap();
        let tool = ViewImage(home.path().to_owned());
        assert!(tool.offered(&ctx));
        for path in [outside.display().to_string(), "../notes.png".into()] {
            assert!(tool
                .call(
                    &ctx,
                    ImageArgs {
                        path,
                        page: None,
                        frame_sec: None,
                        frame_times: None,
                    }
                )
                .await
                .is_err());
        }
        assert!(ctx.tool_image.as_ref().unwrap().get().is_none());
        ctx.turn = TurnAuthority::Background;
        assert!(!tool.offered(&ctx));
        assert!(!RenderPreview(home.path().to_owned()).offered(&ctx));
        ctx.turn = TurnAuthority::Operator;
        ctx.turn_provider = None;
        assert!(!tool.offered(&ctx));
    }
}
