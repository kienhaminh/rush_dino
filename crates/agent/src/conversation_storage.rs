//! SQLite-only representation. Public messages always contain full RichContent.
use rushdino_common::{
    inline_ui::{UiBlock, UI_VERSION},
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ui_blocks: Vec<StoredUiBlock>,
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
    #[serde(default)]
    ui_blocks: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredOpenUiPanel {
    block_index: usize,
    panel: PanelDocument,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredUiBlock {
    block_index: usize,
    ui: UiBlock,
}

/// A block older binaries cannot read, stored as plain text at `blockIndex` plus a sidecar entry.
trait Sidecar: serde::de::DeserializeOwned {
    const LABEL: &'static str;
    fn block_index(&self) -> usize;
    fn fallback(&self) -> &str;
    fn validate(&self) -> Result<()>;
    fn into_block(self) -> RichContentBlock;
}

impl Sidecar for StoredOpenUiPanel {
    const LABEL: &'static str = "OpenUI panel";
    fn block_index(&self) -> usize {
        self.block_index
    }
    fn fallback(&self) -> &str {
        &self.panel.fallback_text
    }
    fn validate(&self) -> Result<()> {
        self.panel.validate()
    }
    fn into_block(self) -> RichContentBlock {
        RichContentBlock::Openui { panel: self.panel }
    }
}

impl Sidecar for StoredUiBlock {
    const LABEL: &'static str = "inline UI block";
    fn block_index(&self) -> usize {
        self.block_index
    }
    fn fallback(&self) -> &str {
        self.ui.display_text()
    }
    fn validate(&self) -> Result<()> {
        if self.ui.version == UI_VERSION && !self.ui.nodes.is_empty() {
            Ok(())
        } else {
            Err(AppError::Validation(format!(
                "unsupported inline UI version {}",
                self.ui.version
            )))
        }
    }
    fn into_block(self) -> RichContentBlock {
        RichContentBlock::Ui { ui: self.ui }
    }
}

pub(super) fn encode_rich_content(
    content: &str,
    rich: Option<&RichContent>,
) -> Result<(Option<String>, &'static str)> {
    let Some(rich) = rich else {
        return Ok((None, "json"));
    };
    if rich.blocks.iter().any(|block| {
        matches!(
            block,
            RichContentBlock::Openui { .. } | RichContentBlock::Ui { .. }
        )
    }) {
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
    let mut ui_blocks = Vec::new();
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
            RichContentBlock::Ui { ui } => {
                ui_blocks.push(StoredUiBlock {
                    block_index,
                    ui: ui.clone(),
                });
                blocks.push(RichContentBlock::FormattedText {
                    text: ui.display_text().to_owned(),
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
        ui_blocks,
    })
}

fn decode_json_rich_content(payload: &str) -> Result<RichContent> {
    let stored: DecodedStoredRichContent = serde_json::from_str(payload)
        .map_err(|error| AppError::Validation(format!("invalid stored rich_content: {error}")))?;
    let mut rich = RichContent {
        fallback_text: stored.fallback_text,
        blocks: stored.blocks,
    };
    restore_sidecar::<StoredOpenUiPanel>(&stored.openui_panels, &mut rich.blocks);
    restore_sidecar::<StoredUiBlock>(&stored.ui_blocks, &mut rich.blocks);
    Ok(rich)
}

fn restore_sidecar<T: Sidecar>(entries: &serde_json::Value, blocks: &mut [RichContentBlock]) {
    let label = T::LABEL;
    let Some(entries) = entries.as_array() else {
        if !entries.is_null() {
            tracing::warn!("ignoring unsupported {label} rich-content extension");
        }
        return;
    };

    let mut recognized = Vec::new();
    for entry in entries {
        match serde_json::from_value::<T>(entry.clone()) {
            Ok(stored) => recognized.push(stored),
            Err(error) => tracing::warn!(%error, "ignoring unsupported stored {label}"),
        }
    }

    let mut seen_indices = std::collections::HashSet::new();
    let mut duplicate_indices = std::collections::HashSet::new();
    for stored in &recognized {
        if !seen_indices.insert(stored.block_index()) {
            duplicate_indices.insert(stored.block_index());
        }
    }
    for stored in recognized {
        if duplicate_indices.contains(&stored.block_index()) {
            tracing::warn!("ignoring duplicate stored {label} block index");
            continue;
        }
        if let Err(error) = stored.validate() {
            tracing::warn!(%error, "ignoring invalid stored {label}");
            continue;
        }
        let Some(block) = blocks.get_mut(stored.block_index()) else {
            tracing::warn!("ignoring stored {label} with an invalid block index");
            continue;
        };
        if !matches!(block, RichContentBlock::FormattedText { text, format: TextFormat::PlainText } if text == stored.fallback())
        {
            tracing::warn!("ignoring stored {label} with a mismatched fallback block");
            continue;
        }
        *block = stored.into_block();
    }
}

#[cfg(test)]
#[path = "conversation_storage_tests.rs"]
mod tests;
