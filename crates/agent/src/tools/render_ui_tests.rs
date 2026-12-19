use super::RenderUiTool;
use crate::{
    caller::Turn, engine::present_message::PresentMessageResult,
    runtime_context::ToolExecutionContext, tool_registry::Tool,
};
use rushdino_common::rich_content::RichContentBlock;
use serde_json::json;

fn desktop_context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("desktop".into()),
        run_id: Some("run-1".into()),
        delegation_depth: 0,
        turn: Turn::Main,
        ..Default::default()
    }
}

#[tokio::test]
async fn render_ui_builds_validated_native_spec_envelope() {
    let tool = RenderUiTool;
    let encoded = tool
        .execute_with_context(
            &desktop_context(),
            json!({
                "title": "Budget Calculator",
                "spec": {
                    "state": { "seats": 12, "price": 20 },
                    "children": [
                        { "type": "slider", "state_key": "seats", "label": "Seats", "min": 1, "max": 100, "step": 1 },
                        { "type": "kpi", "label": "Monthly Total", "expr": "seats * price", "format": "currency", "prefix": "$" },
                        { "type": "button", "label": "Apply Quote", "action": "Approve {{seats}} seats", "style": "primary" }
                    ]
                },
                "summary": "Interactive monthly seat calculator."
            }),
        )
        .await
        .unwrap();

    let decoded = PresentMessageResult::decode(&encoded)
        .unwrap()
        .expect("render_ui returns PresentMessageResult");
    assert_eq!(
        decoded.rich_content.fallback_text,
        "Budget Calculator\nInteractive monthly seat calculator."
    );
    assert_eq!(decoded.rich_content.blocks.len(), 1);
    match &decoded.rich_content.blocks[0] {
        RichContentBlock::UiWidget {
            id,
            title,
            spec,
            summary,
        } => {
            assert!(id.starts_with("ui:"), "{id}");
            assert_eq!(title, "Budget Calculator");
            assert!(spec.is_object());
            assert_eq!(summary, "Interactive monthly seat calculator.");
        }
        other => panic!("expected UiWidget block, got {other:?}"),
    }
}

#[tokio::test]
async fn render_ui_works_for_peer_and_rejects_background_or_delegated_turns() {
    let tool = RenderUiTool;
    let peer_ctx = ToolExecutionContext {
        actor_id: "designer".into(),
        conversation_id: Some("inbox:designer:op".into()),
        turn: Turn::Agent,
        delegation_depth: 0,
        ..desktop_context()
    };
    let ok = tool
        .execute_with_context(
            &peer_ctx,
            json!({
                "title": "Architecture",
                "spec": {
                    "children": [
                        { "type": "diagram", "source": "flowchart LR\nA[Client] --> B[API]" }
                    ]
                },
                "summary": "Client to API flow."
            }),
        )
        .await
        .unwrap();
    assert!(PresentMessageResult::decode(&ok).unwrap().is_some());

    for bad_ctx in [
        ToolExecutionContext {
            turn: Turn::Background,
            ..desktop_context()
        },
        ToolExecutionContext {
            delegation_depth: 1,
            ..desktop_context()
        },
    ] {
        let err = tool
            .execute_with_context(
                &bad_ctx,
                json!({
                    "title": "Widget",
                    "spec": { "children": [{ "type": "text", "text": "Hi" }] },
                    "summary": "Hello"
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(err.error_code(), "render_ui_not_available", "{err}");
    }
}

#[tokio::test]
async fn render_ui_stays_out_of_telegram() {
    let tool = RenderUiTool;
    assert!(Tool::offered(&tool, &desktop_context()));
    for conversation in [
        "telegram-dm:main:1:2",
        "channel-group",
        "inbox-sales@channel-group",
    ] {
        let ctx = ToolExecutionContext {
            conversation_id: Some(conversation.into()),
            ..desktop_context()
        };
        assert!(!Tool::offered(&tool, &ctx), "{conversation}");
        let err = tool
            .execute_with_context(
                &ctx,
                json!({
                    "title": "Widget",
                    "spec": { "children": [{ "type": "text", "text": "Hi" }] },
                    "summary": "Hello"
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(err.error_code(), "widgets_not_in_telegram", "{err}");
    }
}

#[tokio::test]
async fn render_ui_rejects_invalid_specs_and_accepts_charts_and_tables() {
    let tool = RenderUiTool;
    for bad_spec in [
        json!({}),
        json!({ "children": [{ "type": "unknown_widget" }] }),
        json!({ "children": [{ "type": "slider", "state_key": "x", "min": 50, "max": 10 }] }),
        json!({ "children": [{ "type": "button", "label": "Run", "action": "" }] }),
        json!({ "children": [{ "type": "diagram" }] }),
        json!({ "children": [{ "type": "chart", "labels": ["Q1"], "series": [] }] }),
    ] {
        let err = tool
            .execute_with_context(
                &desktop_context(),
                json!({
                    "title": "Invalid Spec",
                    "spec": bad_spec,
                    "summary": "Should be rejected."
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(err.error_code(), "render_ui_invalid_spec", "{err}");
    }

    let valid_chart = tool
        .execute_with_context(
            &desktop_context(),
            json!({
                "title": "Quarterly Metrics",
                "spec": {
                    "children": [
                        {
                            "type": "chart",
                            "kind": "bar",
                            "labels": ["Q1", "Q2", "Q3"],
                            "series": [{ "name": "Revenue", "values": [120, 180, 240], "tone": "accent" }]
                        },
                        {
                            "type": "table",
                            "columns": ["Quarter", "Revenue"],
                            "rows": [["Q1", "$120K"], ["Q2", "$180K"]],
                            "searchable": true,
                            "sortable": true
                        }
                    ]
                },
                "summary": "Q1-Q3 revenue chart and table."
            }),
        )
        .await
        .expect("valid chart + table spec passes");
    assert!(PresentMessageResult::decode(&valid_chart)
        .unwrap()
        .is_some());
}

#[test]
fn build_ui_widget_from_yaml_accepts_slack_blocks_and_body_lists() {
    let yaml_blocks = r#"
title: Dự toán chi phí
state:
  users: 20
blocks:
  - type: slider
    state_key: users
    label: Số lượng user
    min: 5
    max: 200
  - type: kpi
    label: Chi phí tháng
    expr: users * 15
    prefix: "$"
"#;
    let widget = super::build_ui_widget_from_yaml(yaml_blocks, "Tóm tắt chi phí")
        .expect("Slack-style YAML blocks should parse");
    match widget {
        RichContentBlock::UiWidget {
            title,
            spec,
            summary,
            ..
        } => {
            assert_eq!(title, "Dự toán chi phí");
            assert_eq!(summary, "Tóm tắt chi phí");
            assert_eq!(spec["blocks"][1]["type"], "kpi");
        }
        other => panic!("expected UiWidget, got {other:?}"),
    }

    let yaml_body_list = "body:\n  - type: badge\n    label: Ready\n    tone: success\n";
    let body_widget = super::build_ui_widget_from_yaml(yaml_body_list, "Trạng thái sẵn sàng")
        .expect("body list YAML should parse");
    assert!(matches!(body_widget, RichContentBlock::UiWidget { .. }));

    let bad = super::build_ui_widget_from_yaml("title: Broken\nblocks: []\n", "x").unwrap_err();
    assert_eq!(bad.error_code(), "render_ui_invalid_spec");
}

/// The desktop reads the same schema, so what passes here is what it draws: a value it
/// would drop is refused, and the refusal says where it sits.
#[test]
fn widgets_are_refused_for_values_the_desktop_would_drop() {
    let yaml = "blocks:\n  - type: card\n    tone: sparkly\n    children:\n      - type: badge\n        label: Late\n        tone: warning\n";
    let err = super::build_ui_widget_from_yaml(yaml, "x").unwrap_err();
    assert_eq!(err.error_code(), "render_ui_invalid_spec");
    let message = err.to_string();
    assert!(
        message.contains("blocks[0] (card): unknown variant `sparkly`"),
        "{message}"
    );
    assert!(
        !message.contains("badge"),
        "`warning` is an alias of `attention`: {message}"
    );

    let many = (0..7)
        .map(|_| "  - type: kpi\n    label: Users\n")
        .collect::<String>();
    let err = super::build_ui_widget_from_yaml(&format!("blocks:\n{many}"), "x").unwrap_err();
    assert!(err.to_string().contains("; and 2 more"), "{err}");
}

#[test]
fn interactive_ui_skill_recipes_validate_and_contain_no_middots() {
    let doc = include_str!("../../../catalog/skills/interactive-ui/SKILL.md");
    assert!(
        !doc.contains('·'),
        "interactive-ui skill must not contain middle dot separators"
    );

    let mut recipes = Vec::new();
    let mut rest = doc;
    while let Some(start) = rest.find("```yaml\n") {
        let after = &rest[start + "```yaml\n".len()..];
        let end = after.find("\n```").expect("closing yaml fence");
        recipes.push(after[..end].to_owned());
        rest = &after[end + "\n```".len()..];
    }

    assert!(
        recipes.len() >= 4,
        "expected at least 4 YAML recipes in interactive-ui/SKILL.md, found {}",
        recipes.len()
    );

    for (idx, yaml) in recipes.iter().enumerate() {
        let block = super::build_ui_widget_from_yaml(yaml, "Recipe fallback")
            .unwrap_or_else(|err| panic!("recipe #{idx} failed validation: {err}\n{yaml}"));
        match block {
            RichContentBlock::UiWidget {
                title,
                summary,
                spec,
                ..
            } => {
                assert!(!title.trim().is_empty(), "recipe #{idx} missing title");
                assert!(!summary.trim().is_empty(), "recipe #{idx} missing summary");
                assert!(spec.is_object(), "recipe #{idx} spec must be an object");
            }
            other => panic!("expected UiWidget block for recipe #{idx}, got {other:?}"),
        }
    }
}
