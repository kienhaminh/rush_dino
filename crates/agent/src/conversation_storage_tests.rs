use std::collections::BTreeMap;

use rushdino_common::{
    panel::{source_hash, PanelDocument, PANEL_LIBRARY_ID, PANEL_LIBRARY_VERSION, PANEL_VERSION},
    rich_content::{RichContentBlock, TextFormat},
    RichContent,
};
use serde_json::{json, Value};

use super::{decode_rich_content, encode_rich_content};

fn rich_with_panel() -> RichContent {
    let source = "root = Panel([Text(\"Summary\")])".to_owned();
    let panel = PanelDocument {
        version: PANEL_VERSION,
        library_id: PANEL_LIBRARY_ID.to_owned(),
        library_version: PANEL_LIBRARY_VERSION.to_owned(),
        panel_id: "panel-1".to_owned(),
        source_hash: source_hash(&source),
        source,
        snapshot_at: "2026-10-16T00:00:00Z".to_owned(),
        fallback_text: "Projects shown: 0".to_owned(),
        scope_project_id: None,
        data_bindings: BTreeMap::new(),
        actions: Vec::new(),
    };
    RichContent {
        fallback_text: "Plain summary\n\nProjects shown: 0".to_owned(),
        blocks: vec![
            RichContentBlock::FormattedText {
                text: "Plain summary".to_owned(),
                format: TextFormat::PlainText,
            },
            RichContentBlock::Openui { panel },
        ],
    }
}

#[test]
fn openui_round_trips_through_legacy_blocks_and_sidecar() {
    let expected = rich_with_panel();
    let (payload, encoding) =
        encode_rich_content(&expected.fallback_text, Some(&expected)).unwrap();
    assert_eq!(encoding, "json");
    let payload = payload.expect("OpenUI is stored with its compatibility sidecar");
    let stored: serde_json::Value = serde_json::from_str(&payload).unwrap();

    assert_eq!(stored["openuiPanels"][0]["blockIndex"], 1);
    assert_eq!(stored["blocks"][1]["type"], "formatted_text");
    assert_eq!(stored["blocks"][1]["text"], "Projects shown: 0");
    assert!(stored["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|block| block["type"] != "openui"));

    let old_binary_view: RichContent = serde_json::from_value(stored).unwrap();
    assert!(old_binary_view
        .blocks
        .iter()
        .all(|block| !matches!(block, RichContentBlock::Openui { .. })));
    let decoded = decode_rich_content(&expected.fallback_text, Some(&payload), "json")
        .unwrap()
        .unwrap();
    assert_eq!(decoded, expected);
}

#[test]
fn unsupported_openui_sidecars_keep_legacy_fallback_readable() {
    let expected = rich_with_panel();
    let (payload, _) = encode_rich_content(&expected.fallback_text, Some(&expected)).unwrap();
    let payload = payload.unwrap();
    let original: Value = serde_json::from_str(&payload).unwrap();

    let mut future_version = original.clone();
    future_version["futureMetadata"] = json!({"retainedByOlderClients": true});
    future_version["openuiPanels"][0]["panel"]["version"] = json!(99);

    let malformed_panel = json!({
        "fallbackText": expected.fallback_text,
        "blocks": [
            {"type": "formatted_text", "text": "Plain summary", "format": "plain_text"},
            {"type": "formatted_text", "text": "Projects shown: 0", "format": "plain_text"}
        ],
        "openuiPanels": [{"blockIndex": 1, "panel": {"version": 1, "entityType": "future"}}]
    });
    let malformed_extension = json!({
        "fallbackText": expected.fallback_text,
        "blocks": [
            {"type": "formatted_text", "text": "Plain summary", "format": "plain_text"},
            {"type": "formatted_text", "text": "Projects shown: 0", "format": "plain_text"}
        ],
        "openuiPanels": "future extension shape"
    });

    for unsupported in [future_version, malformed_panel, malformed_extension] {
        let stored = serde_json::to_string(&unsupported).unwrap();
        let decoded = decode_rich_content(&expected.fallback_text, Some(&stored), "json")
            .unwrap()
            .unwrap();

        assert_eq!(decoded.fallback_text, expected.fallback_text);
        assert!(matches!(
            &decoded.blocks[1],
            RichContentBlock::FormattedText { text, format: TextFormat::PlainText }
                if text == "Projects shown: 0"
        ));
    }
}

#[test]
fn inline_ui_round_trips_beside_an_openui_panel() {
    let mut expected = rich_with_panel();
    let compiled = RichContent::from_markdown("<Metric label=\"Seats\" value={8} />");
    let ui = compiled.blocks[0].clone();
    assert!(matches!(ui, RichContentBlock::Ui { .. }));
    expected.blocks.push(ui);
    expected.fallback_text.push_str("\n\nSeats: 8");

    let (payload, encoding) =
        encode_rich_content(&expected.fallback_text, Some(&expected)).unwrap();
    assert_eq!(encoding, "json");
    let payload = payload.unwrap();
    let stored: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(stored["openuiPanels"][0]["blockIndex"], 1);
    assert_eq!(stored["uiBlocks"][0]["blockIndex"], 2);
    assert_eq!(stored["blocks"][2]["type"], "formatted_text");
    assert_eq!(stored["blocks"][2]["text"], "Seats: 8");

    let old_binary_view: RichContent = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(old_binary_view.blocks.len(), 3);
    let decoded = decode_rich_content(&expected.fallback_text, Some(&payload), "json")
        .unwrap()
        .unwrap();
    assert_eq!(decoded, expected);

    let mut future = stored;
    future["uiBlocks"][0]["ui"]["version"] = json!(99);
    let decoded = decode_rich_content(
        &expected.fallback_text,
        Some(&serde_json::to_string(&future).unwrap()),
        "json",
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        &decoded.blocks[2],
        RichContentBlock::FormattedText { text, .. } if text == "Seats: 8"
    ));
}
