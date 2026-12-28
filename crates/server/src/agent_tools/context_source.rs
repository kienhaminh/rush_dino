//! Read the immutable revision referenced by a chat attachment.
use std::sync::Arc;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_agent::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::{
    context_sources,
    media_extract::{
        self, FrameSheet, MediaKind, MAX_AUDIO_FILE, MAX_IMAGE_FILE, MAX_OFFICE_FILE, MAX_PDF_FILE,
        MAX_VIDEO_FILE,
    },
};

const MAX_EXTRACTED_OFFICE_BYTES: usize = 512 * 1024;

pub(super) struct ContextSource {
    pub pool: Arc<SqlitePool>,
    pub audio_transcriber: Option<Arc<crate::audio_transcribe::AudioTranscriptionService>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceArgs {
    /// The 64-character revision ID after rushdino://source/ in the attachment.
    source_id: String,
    /// First byte to read for text/extracted/raw paging. Use nextOffset for the following page.
    offset: Option<u64>,
    /// Page length in bytes, from 1 to 32768. Defaults to 8192.
    length: Option<usize>,
    /// Optional 1-based page number to render a PDF page visually.
    #[schemars(range(min = 1))]
    page: Option<u32>,
    /// Optional timestamp in seconds to extract a frame from a video attachment.
    frame_sec: Option<f64>,
    /// Video timestamps in seconds for one contact sheet, in order. Omit frame_sec and raw.
    #[schemars(length(min = 1, max = 12))]
    frame_times: Option<Vec<f64>>,
    /// When true, return raw UTF-8/base64 bytes instead of smart media/document extraction.
    raw: Option<bool>,
}

impl ContextSource {
    /// Whether the turn reads for chat `owner`. Delegates inherit the runtime's root run; a
    /// reference in a task brief alone does not grant access to another conversation.
    async fn can_read(&self, ctx: &ToolContext, owner: &str) -> Result<bool> {
        Ok(
            rushdino_agent::conversation::source_access::trusted_chat(&self.pool, ctx)
                .await?
                .as_deref()
                == Some(owner),
        )
    }

    async fn read_raw_page(
        &self,
        ctx: &ToolContext,
        source: &context_sources::Source,
        offset: u64,
        length: usize,
    ) -> Result<Value> {
        let bytes = context_sources::read_range(&self.pool, source, offset, length).await?;
        let (content, encoding, consumed) =
            page_content(&bytes, offset + (bytes.len() as u64) < source.size);
        let end = offset + consumed as u64;
        if consumed > 0 || source.size == 0 {
            ctx.source_reads.record(&source.id, &source.name);
        }
        Ok(json!({
            "sourceId": source.id, "name": source.name, "sha256": source.sha256,
            "url": format!("rushdino://source/{}", source.id),
            "size": source.size, "offset": offset, "nextOffset": (end < source.size).then_some(end),
            "encoding": encoding, "content": content,
        }))
    }
}

#[async_trait]
impl TypedTool for ContextSource {
    type Args = SourceArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::CONTEXT_SOURCE;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
    }

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::Conversation
    }

    async fn call(&self, ctx: &ToolContext, args: SourceArgs) -> Result<Value> {
        let source = context_sources::metadata(&self.pool, &args.source_id).await?;
        if !source.ready || !self.can_read(ctx, &source.conversation_id).await? {
            return Err(AppError::NotFound("context hub source".into()));
        }
        let sheet = FrameSheet::requested(args.frame_sec, args.frame_times.as_deref())?;
        let offset = args.offset.unwrap_or(0);
        let length = args.length.unwrap_or(8192);
        if !(1..=32768).contains(&length) || offset > source.size {
            // Allow paging past original raw size when reading extracted document text.
            if !(1..=32768).contains(&length) {
                return Err(AppError::Validation("invalid source byte range".into()));
            }
        }
        if args.raw == Some(true) {
            if sheet.is_some() {
                return Err(AppError::Validation(
                    "Omit raw when using frame_times.".into(),
                ));
            }
            if offset > source.size {
                return Err(AppError::Validation("invalid source byte range".into()));
            }
            return self.read_raw_page(ctx, &source, offset, length).await;
        }

        let head =
            context_sources::read_range(&self.pool, &source, 0, source.size.min(8192) as usize)
                .await?;
        let kind = media_extract::classify_bytes_and_name(&head, None, Some(&source.name));
        if sheet.is_some() && kind != MediaKind::Video {
            return Err(AppError::Validation("frame_times requires a video.".into()));
        }
        let url = format!("rushdino://source/{}", source.id);
        let ext = source
            .name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();

        match kind {
            MediaKind::Text => {
                if offset > source.size {
                    return Err(AppError::Validation("invalid source byte range".into()));
                }
                self.read_raw_page(ctx, &source, offset, length).await
            }
            MediaKind::Image => {
                let bytes =
                    context_sources::read_all_bounded(&self.pool, &source, MAX_IMAGE_FILE as u64)
                        .await?;
                ctx.source_reads.record(&source.id, &source.name);
                if let Some(slot) = ctx.tool_image.as_ref() {
                    let image = tokio::task::spawn_blocking(move || {
                        media_extract::prepare_tool_image(bytes)
                    })
                    .await
                    .map_err(|e| AppError::Agent(format!("Image worker failed: {e}")))??;
                    let response = json!({
                        "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                        "url": url, "size": source.size, "mediaKind": "image",
                        "attached": true, "width": image.width, "height": image.height,
                        "format": image.mime_type, "bytes": image.data.len(),
                    });
                    let _ = slot.set(image);
                    Ok(response)
                } else {
                    Ok(json!({
                        "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                        "url": url, "size": source.size, "mediaKind": "image",
                        "attached": false,
                        "hint": "Call context_source for at most 4 images per batch in an interactive turn to inspect pixels visually.",
                    }))
                }
            }
            MediaKind::Pdf => {
                let bytes =
                    context_sources::read_all_bounded(&self.pool, &source, MAX_PDF_FILE as u64)
                        .await?;
                ctx.source_reads.record(&source.id, &source.name);
                if let Some(page) = args.page {
                    let page_text = media_extract::extract_pdf_text(&bytes, Some(page))
                        .await
                        .ok()
                        .map(|(t, _)| t)
                        .filter(|t| !t.is_empty());
                    let page_count =
                        rushdino_agent::media::documents::estimate_pdf_page_count(&bytes);
                    match media_extract::render_pdf_page_png(&bytes, page).await {
                        Ok(png) => {
                            if let Some(slot) = ctx.tool_image.as_ref() {
                                let image = tokio::task::spawn_blocking(move || {
                                    media_extract::prepare_tool_image(png)
                                })
                                .await
                                .map_err(|e| {
                                    AppError::Agent(format!("Image worker failed: {e}"))
                                })??;
                                let meta = json!({
                                    "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                                    "url": url, "size": source.size, "mediaKind": "pdf",
                                    "page": page, "pageCount": page_count,
                                    "attached": true, "width": image.width, "height": image.height,
                                    "format": image.mime_type, "bytes": image.data.len(),
                                    "content": page_text,
                                });
                                let _ = slot.set(image);
                                return Ok(meta);
                            }
                            return Ok(json!({
                                "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                                "url": url, "size": source.size, "mediaKind": "pdf",
                                "page": page, "pageCount": page_count,
                                "attached": false, "content": page_text,
                            }));
                        }
                        Err(err) => {
                            return Ok(json!({
                                "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                                "url": url, "size": source.size, "mediaKind": "pdf",
                                "page": page, "pageCount": page_count,
                                "attached": false, "content": page_text,
                                "note": err,
                            }));
                        }
                    }
                }

                let (text, page_count) = media_extract::extract_pdf_text(&bytes, None)
                    .await
                    .map_err(|err| AppError::Validation(err.to_owned()))?;
                if text.trim().is_empty() {
                    let rendered = media_extract::render_pdf_page_png(&bytes, 1).await;
                    let (attached, width, height, format, note) = match (rendered, ctx.tool_image.as_ref()) {
                        (Ok(png), Some(slot)) => {
                            let image = tokio::task::spawn_blocking(move || {
                                media_extract::prepare_tool_image(png)
                            })
                            .await
                            .map_err(|e| AppError::Agent(format!("Image worker failed: {e}")))??;
                            let info = (true, Some(image.width), Some(image.height), Some(image.mime_type), None);
                            let _ = slot.set(image);
                            info
                        }
                        (Err(err), _) => (false, None, None, None, Some(err.to_owned())),
                        (Ok(_), None) => (
                            false,
                            None,
                            None,
                            None,
                            Some("Request up to four visual inputs per batch in an interactive turn.".to_owned()),
                        ),
                    };
                    return Ok(json!({
                        "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                        "url": url, "size": source.size, "mediaKind": "pdf",
                        "page": 1, "pageCount": page_count, "attached": attached,
                        "width": width, "height": height, "format": format,
                        "content": "No selectable text found; rendered page 1 for visual inspection.",
                        "note": note,
                    }));
                }

                let (slice, next_offset) = page_utf8_text(&text, offset, length)?;
                Ok(json!({
                    "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                    "url": url, "size": source.size, "mediaKind": "pdf",
                    "pageCount": page_count, "encoding": "utf-8",
                    "offset": offset, "nextOffset": next_offset,
                    "content": slice,
                    "hint": "Pass page (1-based) to visually inspect charts, diagrams, or layouts.",
                }))
            }
            MediaKind::Docx | MediaKind::Xlsx | MediaKind::Pptx => {
                let bytes =
                    context_sources::read_all_bounded(&self.pool, &source, MAX_OFFICE_FILE as u64)
                        .await?;
                let text =
                    media_extract::extract_office_text(kind, bytes, MAX_EXTRACTED_OFFICE_BYTES)
                        .await
                        .map_err(|err| AppError::Validation(err.to_owned()))?;
                ctx.source_reads.record(&source.id, &source.name);
                let (slice, next_offset) = page_utf8_text(&text, offset, length)?;
                Ok(json!({
                    "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                    "url": url, "size": source.size, "mediaKind": kind.as_str(),
                    "encoding": "utf-8", "offset": offset, "nextOffset": next_offset,
                    "content": slice,
                }))
            }
            MediaKind::Audio => {
                let bytes =
                    context_sources::read_all_bounded(&self.pool, &source, MAX_AUDIO_FILE as u64)
                        .await?;
                ctx.source_reads.record(&source.id, &source.name);
                let metadata = media_extract::probe_media(&bytes, &ext).await;
                let (transcript, note) = match &self.audio_transcriber {
                    Some(service) => match service.transcribe(&bytes, &ext).await {
                        Ok(t) => (Some(t), None),
                        Err(err) => (None, Some(err)),
                    },
                    None => (
                        None,
                        Some(
                            "No audio transcription provider is configured. Sign in with OpenAI (Codex CLI) or set a Gemini API key."
                                .to_owned(),
                        ),
                    ),
                };
                Ok(json!({
                    "sourceId": source.id, "name": source.name, "sha256": source.sha256,
                    "url": url, "size": source.size, "mediaKind": "audio",
                    "metadata": metadata, "transcript": transcript, "note": note,
                }))
            }
            MediaKind::Video => {
                let bytes =
                    context_sources::read_all_bounded(&self.pool, &source, MAX_VIDEO_FILE as u64)
                        .await?;
                ctx.source_reads.record(&source.id, &source.name);
                let metadata = media_extract::probe_media(&bytes, &ext).await;
                let mut result = if let Some(sheet) = sheet {
                    if ctx.tool_image.is_some() {
                        super::vision::attach_video_sheet(ctx, &bytes, sheet).await?
                    } else {
                        json!({
                            "attached": false,
                            "note": "Request up to four visual inputs per batch in an interactive turn.",
                        })
                    }
                } else {
                    match media_extract::extract_video_frame_png(&bytes, args.frame_sec).await {
                        Ok((png, frame_sec)) if ctx.tool_image.is_some() => {
                            let mut image = super::vision::attach(ctx, move || Ok(png)).await?;
                            image["frameSec"] = json!(frame_sec);
                            image["hint"] = json!("Pass frame_sec to inspect another timestamp.");
                            image
                        }
                        Ok((_, frame_sec)) => json!({
                            "frameSec": frame_sec, "attached": false,
                            "hint": "Pass frame_sec in an interactive turn to inspect a video frame visually.",
                        }),
                        Err(err) => json!({"attached": false, "note": err}),
                    }
                };
                result["sourceId"] = json!(source.id);
                result["name"] = json!(source.name);
                result["sha256"] = json!(source.sha256);
                result["url"] = json!(url);
                result["size"] = json!(source.size);
                result["mediaKind"] = json!("video");
                result["metadata"] = json!(metadata);
                Ok(result)
            }
            MediaKind::Binary => {
                if offset > source.size {
                    return Err(AppError::Validation("invalid source byte range".into()));
                }
                self.read_raw_page(ctx, &source, offset, length).await
            }
        }
    }
}

fn page_utf8_text(text: &str, offset: u64, length: usize) -> Result<(String, Option<u64>)> {
    let total = text.len() as u64;
    if offset > total {
        return Err(AppError::Validation("invalid source byte range".into()));
    }
    let start = offset as usize;
    let end = text.len().min(start.saturating_add(length));
    let safe_start = if text.is_char_boundary(start) {
        start
    } else {
        text.floor_char_boundary(start)
    };
    let safe_end = if text.is_char_boundary(end) {
        end
    } else {
        text.floor_char_boundary(end)
    };
    let slice = text[safe_start..safe_end].to_owned();
    let next_offset = (safe_end < text.len()).then_some(safe_end as u64);
    Ok((slice, next_offset))
}

fn page_content(bytes: &[u8], has_more: bool) -> (String, &'static str, usize) {
    if !bytes.contains(&0) {
        match std::str::from_utf8(bytes) {
            Ok(text) => return (text.to_owned(), "utf-8", bytes.len()),
            Err(error) if has_more && error.error_len().is_none() && error.valid_up_to() > 0 => {
                // The following page begins at the first byte of the incomplete character.
                let len = error.valid_up_to();
                return (
                    String::from_utf8_lossy(&bytes[..len]).into_owned(),
                    "utf-8",
                    len,
                );
            }
            _ => {}
        }
    }
    (STANDARD.encode(bytes), "base64", bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn attached_video_sheet_is_scoped_to_the_chat_and_uses_one_image_slot() {
        let Some(bytes) = media_extract::tests::video_sample() else {
            return;
        };
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let source = context_sources::start(
            &pool,
            context_sources::StartRequest {
                conversation_id: "owner".into(),
                name: "sample.mp4".into(),
                sha256: rushdino_common::digest::sha256_hex(&bytes),
                size: bytes.len() as u64,
            },
        )
        .await
        .unwrap();
        context_sources::write_piece(&pool, &source.id, 0, &bytes)
            .await
            .unwrap();
        context_sources::finish(&pool, &source.id).await.unwrap();
        let tool = ContextSource {
            pool,
            audio_transcriber: None,
        };
        let args = || {
            serde_json::from_value::<SourceArgs>(json!({
                "source_id": source.id, "frame_times": [0.25, 1.5]
            }))
            .unwrap()
        };
        let mut ctx = ToolContext {
            turn: rushdino_agent::caller::TurnAuthority::Operator,
            conversation_id: Some("other".into()),
            tool_image: Some(Arc::default()),
            ..Default::default()
        };
        assert!(matches!(
            tool.call(&ctx, args()).await,
            Err(AppError::NotFound(_))
        ));
        assert!(ctx.tool_image.as_ref().unwrap().get().is_none());
        ctx.conversation_id = Some("owner".into());
        let result = tool.call(&ctx, args()).await.unwrap();
        assert_eq!(result["times"], json!([0.25, 1.5]));
        assert_eq!(result["columns"], 2);
        assert_eq!(result["metadata"]["width"], 320);
        assert_eq!(result["url"], format!("rushdino://source/{}", source.id));
        assert_eq!(result["attached"], true);
        assert!(result.to_string().len() < 1024);
        let pixels = ctx.tool_image.as_ref().unwrap().get().unwrap();
        let sheet = image::load_from_memory(&pixels.data).unwrap().to_rgb8();
        assert!(sheet.get_pixel(100, 90)[0] > 180);
        assert!(sheet.get_pixel(420, 90)[2] > 180);

        ctx.tool_image = None;
        let unavailable = tool.call(&ctx, args()).await.unwrap();
        assert_eq!(unavailable["attached"], false);
        assert!(unavailable["times"].is_null());
    }

    #[test]
    fn page_preserves_utf8_boundary_and_binary_bytes() {
        let text = "Ađủ".as_bytes();
        assert_eq!(page_content(&text[..2], true), ("A".into(), "utf-8", 1));
        assert_eq!(page_content(&text[1..], false), ("đủ".into(), "utf-8", 5));
        let bytes = [0, 255, 3];
        assert_eq!(
            page_content(&bytes, false),
            (STANDARD.encode(bytes), "base64", 3)
        );
    }

    #[test]
    fn extracted_text_paging_respects_utf8_boundaries() {
        let (first, next) = page_utf8_text("Ađủ", 0, 2).unwrap();
        assert_eq!(first, "A");
        assert_eq!(next, Some(1));
        let (rest, next) = page_utf8_text("Ađủ", 1, 10).unwrap();
        assert_eq!(rest, "đủ");
        assert_eq!(next, None);
    }
}
