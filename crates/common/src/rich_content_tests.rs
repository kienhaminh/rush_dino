use super::*;

#[test]
fn fallback_text_keeps_json_verbatim_and_renders_markdown_as_plain_text() {
    let object = r#"{"summary":"- *one*\n- _two_","evidence":["\"quoted\" [link](x)"]}"#;
    let array = "[\"a\\\\b\", \"#heading\"]";
    for (case, input, expected) in [
        (
            "JSON object keeps escapes and markdown characters",
            object.to_owned(),
            object,
        ),
        (
            "JSON array is trimmed but otherwise verbatim",
            format!("  {array}\n"),
            array,
        ),
        (
            "markdown is rendered as plain text",
            "**bold** and \\*escaped\\*".to_owned(),
            "bold and *escaped*",
        ),
    ] {
        assert_eq!(
            RichContent::from_markdown(input).fallback_text,
            expected,
            "{case}"
        );
    }
}

#[test]
fn inline_web_sources_survive_plain_text_delivery() {
    let reply = RichContent::from_markdown(
        "Chi tiết trong [bản **cập nhật**](https://example.org/news).\n\nXem thêm <https://example.org/demo>.",
    );
    assert_eq!(
        reply.fallback_text,
        "Chi tiết trong bản cập nhật (https://example.org/news).\nXem thêm https://example.org/demo."
    );
}

#[test]
fn ui_widget_validates_bounds_serializes_and_renders_plain_text_without_markup() {
    let valid = RichContent {
        fallback_text: "Revenue chart\nQ4 grew 24% YoY.".to_owned(),
        blocks: vec![RichContentBlock::UiWidget {
            id: "ui:test-1".to_owned(),
            title: "Revenue chart".to_owned(),
            spec: serde_json::json!({
                "children": [
                    { "type": "kpi", "label": "Q4 Growth", "value": 24, "unit": "%" },
                    { "type": "button", "label": "Zoom Q4", "action": "Zoom Q4" }
                ]
            }),
            summary: "Q4 grew 24% YoY.".to_owned(),
        }],
    };
    valid.validate().expect("valid UiWidget passes validation");

    let encoded = serde_json::to_string(&valid).unwrap();
    let decoded: RichContent = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, valid);

    let plain = render_blocks_as_plain_text(&valid.blocks);
    assert_eq!(plain, "Revenue chart\nQ4 grew 24% YoY.");

    let bad_spec = RichContent {
        fallback_text: "Summary".to_owned(),
        blocks: vec![RichContentBlock::UiWidget {
            id: "ui:test-2".to_owned(),
            title: "Not object".to_owned(),
            spec: serde_json::json!([1, 2, 3]),
            summary: "Summary".to_owned(),
        }],
    };
    assert!(bad_spec.validate().is_err());

    let oversized_spec = RichContent {
        fallback_text: "Summary".to_owned(),
        blocks: vec![RichContentBlock::UiWidget {
            id: "ui:test-3".to_owned(),
            title: "Oversized".to_owned(),
            spec: serde_json::json!({ "blob": "a".repeat(MAX_UI_WIDGET_SPEC_BYTES) }),
            summary: "Summary".to_owned(),
        }],
    };
    assert!(oversized_spec.validate().is_err());
}

#[test]
fn parse_ui_yaml_accepts_compact_yaml_and_json_and_rejects_invalid_inputs() {
    let yaml = "title: Cost Check\nstate:\n  seats: 5\nblocks:\n  - type: kpi\n    label: Total\n    expr: seats * 20\n";
    let parsed = RichContent::parse_ui_yaml(yaml).expect("valid YAML UI spec");
    assert_eq!(parsed["title"], "Cost Check");
    assert_eq!(parsed["state"]["seats"], 5);
    assert_eq!(parsed["blocks"][0]["type"], "kpi");

    let json = r#"{"blocks":[{"type":"text","text":"Hi"}]}"#;
    let parsed_json = RichContent::parse_ui_yaml(json).expect("JSON also valid YAML");
    assert_eq!(parsed_json["blocks"][0]["text"], "Hi");

    assert!(RichContent::parse_ui_yaml("   ").is_err());
    assert!(RichContent::parse_ui_yaml("- just a list").is_err());
    assert!(RichContent::parse_ui_yaml("title: [unclosed").is_err());
}

#[test]
fn markdown_keeps_what_the_fallback_text_drops() {
    let reply = "**Done**, see [the plan](rushdino://space/a1/plan.md).\n\n\
        ```sql\nselect 1\n```\n\n\
        - [Prices](https://example.org/prices)\n- [Terms](https://example.org/terms_(2026))";
    let content = RichContent::from_markdown(reply);
    assert!(!content.fallback_text.contains("rushdino://"));
    assert_eq!(
        RichContent::from_markdown(content.markdown()).blocks,
        content.blocks
    );
    let kept = content.markdown();
    for part in [
        "**Done**, see [the plan](rushdino://space/a1/plan.md).",
        "```sql\nselect 1\n```",
        "[Prices](https://example.org/prices)",
    ] {
        assert!(kept.contains(part), "{kept}");
    }
}
