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
