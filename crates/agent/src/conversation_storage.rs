//! SQLite-only representation. Public messages always contain full RichContent.
use rushdino_common::{
    panel::PanelDocument,
    rich_content::{RichContentBlock, TextFormat},
    AppError, Result, RichContent,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredRichContent {
    fallback_text: String,
    blocks: Vec<RichContentBlock>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    openui_panels: Vec<StoredOpenUiPanel>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecodedStoredRichContent {
    fallback_text: String,
    #[serde(default)]
    blocks: Vec<RichContentBlock>,
    // This is an optional compatibility extension. Keep it raw until each
    // entry has been independently recognized so future versions cannot make
    // otherwise-readable historical messages fail to load.
    #[serde(default)]
    openui_panels: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredOpenUiPanel {
    block_index: usize,
    panel: PanelDocument,
}

pub(super) fn encode_rich_content(
    content: &str,
    rich: Option<&RichContent>,
) -> Result<(Option<String>, &'static str)> {
    let Some(rich) = rich else {
        return Ok((None, "json"));
    };
    if rich
        .blocks
        .iter()
        .any(|block| matches!(block, RichContentBlock::Openui { .. }))
    {
        rich.validate()?;
        let stored = legacy_compatible(rich)?;
        return serde_json::to_string(&stored)
            .map(|json| (Some(json), "json"))
            .map_err(|error| AppError::Validation(format!("invalid rich_content JSON: {error}")));
    }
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

fn legacy_compatible(rich: &RichContent) -> Result<StoredRichContent> {
    let mut blocks = Vec::with_capacity(rich.blocks.len());
    let mut openui_panels = Vec::new();
    for block in &rich.blocks {
        let block_index = blocks.len();
        match block {
            RichContentBlock::Openui { panel } => {
                openui_panels.push(StoredOpenUiPanel {
                    block_index,
                    panel: panel.clone(),
                });
                blocks.push(RichContentBlock::FormattedText {
                    text: panel.fallback_text.clone(),
                    format: TextFormat::PlainText,
                });
            }
            block => blocks.push(block.clone()),
        }
    }
    Ok(StoredRichContent {
        fallback_text: rich.fallback_text.clone(),
        blocks,
        openui_panels,
    })
}

fn decode_json_rich_content(payload: &str) -> Result<RichContent> {
    let stored: DecodedStoredRichContent = serde_json::from_str(payload)
        .map_err(|error| AppError::Validation(format!("invalid stored rich_content: {error}")))?;
    let mut rich = RichContent {
        fallback_text: stored.fallback_text,
        blocks: stored.blocks,
    };
    let Some(entries) = stored.openui_panels.as_array() else {
        if !stored.openui_panels.is_null() {
            tracing::warn!("ignoring unsupported OpenUI rich-content extension");
        }
        return Ok(rich);
    };

    let mut recognized = Vec::new();
    for entry in entries {
        match serde_json::from_value::<StoredOpenUiPanel>(entry.clone()) {
            Ok(panel) => recognized.push(panel),
            Err(error) => tracing::warn!(%error, "ignoring unsupported stored OpenUI panel"),
        }
    }

    let mut seen_indices = std::collections::HashSet::new();
    let mut duplicate_indices = std::collections::HashSet::new();
    for panel in &recognized {
        if !seen_indices.insert(panel.block_index) {
            duplicate_indices.insert(panel.block_index);
        }
    }
    for stored_panel in recognized {
        if duplicate_indices.contains(&stored_panel.block_index) {
            tracing::warn!("ignoring duplicate stored OpenUI block index");
            continue;
        }
        if let Err(error) = stored_panel.panel.validate() {
            tracing::warn!(%error, "ignoring invalid stored OpenUI panel");
            continue;
        }
        let Some(block) = rich.blocks.get_mut(stored_panel.block_index) else {
            tracing::warn!("ignoring stored OpenUI panel with an invalid block index");
            continue;
        };
        if !matches!(block, RichContentBlock::FormattedText { text, format: TextFormat::PlainText } if text == &stored_panel.panel.fallback_text)
        {
            tracing::warn!("ignoring stored OpenUI panel with a mismatched fallback block");
            continue;
        }
        *block = RichContentBlock::Openui {
            panel: stored_panel.panel,
        };
    }
    Ok(rich)
}

#[cfg(test)]
#[path = "conversation_storage_tests.rs"]
mod tests;
