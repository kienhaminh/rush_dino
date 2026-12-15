//! SQLite-only representation. Public messages always contain full RichContent.
use rushdino_common::{
    rich_content::{RichContentBlock, TextFormat},
    AppError, Result, RichContent,
};

pub(super) fn encode_rich_content(
    content: &str,
    rich: Option<&RichContent>,
) -> Result<(Option<String>, &'static str)> {
    let Some(rich) = rich else {
        return Ok((None, "json"));
    };
    if rich.fallback_text != content {
        return serde_json::to_string(rich)
            .map(|json| (Some(json), "json"))
            .map_err(|error| AppError::Validation(format!("invalid rich_content JSON: {error}")));
    }
    if let [RichContentBlock::FormattedText { text, format }] = rich.blocks.as_slice() {
        if text == content {
            return Ok((
                None,
                match format {
                    TextFormat::PlainText => "plain_text",
                    TextFormat::Markdown => "markdown",
                },
            ));
        }
    }
    serde_json::to_string(&rich.blocks)
        .map(|json| (Some(json), "blocks"))
        .map_err(|error| AppError::Validation(format!("invalid rich_content blocks: {error}")))
}

pub(super) fn decode_rich_content(
    content: &str,
    payload: Option<&str>,
    encoding: &str,
) -> Result<Option<RichContent>> {
    match encoding {
        "json" => payload.map(decode_json_rich_content).transpose(),
        "plain_text" | "markdown" => Ok(Some(RichContent {
            fallback_text: content.to_owned(),
            blocks: vec![RichContentBlock::FormattedText {
                text: content.to_owned(),
                format: if encoding == "markdown" {
                    TextFormat::Markdown
                } else {
                    TextFormat::PlainText
                },
            }],
        })),
        "blocks" => {
            let payload = payload
                .ok_or_else(|| AppError::Validation("missing stored rich_content blocks".into()))?;
            let blocks = serde_json::from_str(payload).map_err(|error| {
                AppError::Validation(format!("invalid stored rich_content blocks: {error}"))
            })?;
            Ok(Some(RichContent {
                fallback_text: content.to_owned(),
                blocks,
            }))
        }
        _ => Err(AppError::Validation(format!(
            "unknown rich_content encoding {encoding:?}"
        ))),
    }
}

fn decode_json_rich_content(payload: &str) -> Result<RichContent> {
    serde_json::from_str(payload)
        .map_err(|error| AppError::Validation(format!("invalid stored rich_content: {error}")))
}
