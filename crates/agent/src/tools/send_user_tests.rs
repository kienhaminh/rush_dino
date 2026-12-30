use super::SendUserTool;
use crate::{
    caller::TurnAuthority, engine::present_message::PresentMessageResult,
    runtime_context::ToolExecutionContext, tool_registry::Tool,
};
use rushdino_common::rich_content::RichContentBlock;
use serde_json::json;
use std::sync::Arc;

async fn test_pool() -> Arc<sqlx::SqlitePool> {
    Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
}

fn context() -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("desktop".into()),
        run_id: Some("run-1".into()),
        delegation_depth: 0,
        workspace_override: None,
        space_binding: crate::space_binding::SpaceBinding::None,
        root_run_id: None,
        root_chat: None,
        trigger: Default::default(),
        turn: TurnAuthority::Operator,
        ..Default::default()
    }
}
#[tokio::test]
async fn send_user_records_notification_and_returns_presentation_envelope() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-desktop-1','assistant','running','desktop','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();

    let tool = SendUserTool::new(pool.clone());
    let ctx = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        run_id: Some("run-desktop-1".into()),
        ..context()
    };
    let encoded = tool
        .execute_with_context(&ctx, json!({"text": "  Đã kiểm tra xong cấu hình.  "}))
        .await
        .unwrap();

    let decoded = PresentMessageResult::decode(&encoded)
        .unwrap()
        .expect("send_user returns a PresentMessageResult envelope");
    assert_eq!(
        decoded.rich_content.fallback_text,
        "Đã kiểm tra xong cấu hình."
    );
    assert!(decoded.output.contains("\"status\":\"sent\""));

    let stored_texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='desktop' AND run_id='run-desktop-1'",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(stored_texts, vec!["Đã kiểm tra xong cấu hình."]);
    sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id='run-desktop-1'")
        .execute(&*pool)
        .await
        .unwrap();
    assert!(tool
        .execute_with_context(&ctx, json!({"text":"too late"}))
        .await
        .is_err());
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM user_notifications WHERE run_id='run-desktop-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(
        count, 1,
        "delivered progress remains, late progress is refused"
    );
}

#[tokio::test]
async fn channel_notification_matches_the_plain_text_final_with_its_source() {
    let pool = test_pool().await;
    let ctx = ToolExecutionContext {
        conversation_id: Some("channel-group".into()),
        ..context()
    };
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('channel-group','Group','channel','now','now')")
        .execute(&*pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-1','assistant','running','channel-group','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();
    let sent = SendUserTool::new(pool.clone())
        .execute_with_context(
            &ctx,
            json!({"text":"Đây là [nguồn](https://example.org/news).","final":true}),
        )
        .await
        .unwrap();
    let reply = PresentMessageResult::decode(&sent).unwrap().unwrap();
    let notification: String =
        sqlx::query_scalar("SELECT text FROM user_notifications WHERE run_id='run-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(notification, "Đây là nguồn (https://example.org/news).");
    assert_eq!(notification, reply.rich_content.fallback_text);
}

#[tokio::test]
async fn send_user_works_for_peer_bots_and_rejects_background_turns() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES('inbox:writer:op','writer: inbox','agent','inbox','now','now')")
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-peer-1','assistant','running','inbox:writer:op','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let peer_ctx = ToolExecutionContext {
        actor_id: "writer".into(),
        conversation_id: Some("inbox:writer:op".into()),
        run_id: Some("run-peer-1".into()),
        turn: TurnAuthority::Agent,
        ..context()
    };
    let encoded = tool
        .execute_with_context(&peer_ctx, json!({"text": "Peer progress update."}))
        .await
        .unwrap();
    let decoded = PresentMessageResult::decode(&encoded)
        .unwrap()
        .expect("peer send_user returns a PresentMessageResult envelope");
    assert_eq!(decoded.rich_content.fallback_text, "Peer progress update.");

    let widget = tool.execute_with_context(
        &peer_ctx,
        json!({"ui":{"title":"Architecture","children":[{"type":"diagram","source":"flowchart LR\nA[Client] --> B[API]"}],"summary":"Client to API flow."}}),
    ).await.unwrap();
    let reply = PresentMessageResult::decode(&widget).unwrap().unwrap();
    assert!(matches!(
        reply.rich_content.blocks.as_slice(),
        [RichContentBlock::UiWidget { .. }]
    ));

    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='inbox:writer:op' AND run_id='run-peer-1' ORDER BY rowid",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        stored,
        vec!["Peer progress update.", "Architecture\nClient to API flow."]
    );

    let bg_ctx = ToolExecutionContext {
        turn: TurnAuthority::Background,
        ..context()
    };
    let err = tool
        .execute_with_context(&bg_ctx, json!({"text": "No"}))
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), "send_user_not_available", "{err}");
}

#[tokio::test]
async fn peer_desktop_progress_send_user_mirrors_to_agent_messages_without_duplicating_final() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES('inbox:writer:op','writer: inbox','agent','inbox','now','now')")
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-peer-desktop','assistant','running','inbox:writer:op','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let peer_ctx = ToolExecutionContext {
        actor_id: "writer".into(),
        conversation_id: Some("inbox:writer:op".into()),
        run_id: Some("run-peer-desktop".into()),
        delegation_depth: 0,
        turn: TurnAuthority::Agent,
        desktop_turn: true,
        operator_chat_id: Some("desktop-peer:writer".into()),
        mission_id: Some("mission-1".into()),
        root_run_id: Some("root-run-1".into()),
        ..context()
    };

    tool.execute_with_context(&peer_ctx, json!({"text": "Checking files now"}))
        .await
        .unwrap();
    tool.execute_with_context(&peer_ctx, json!({"text": "All done", "final": true}))
        .await
        .unwrap();

    let notif_texts: Vec<String> = sqlx::query_scalar(
        "SELECT text FROM user_notifications WHERE conversation_id='inbox:writer:op' AND run_id='run-peer-desktop' ORDER BY rowid",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(notif_texts, vec!["Checking files now", "All done"]);

    let mirrored: Vec<(String, String, String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT from_agent, to_agent, content, state, kind, root_chat_conversation_id FROM bot_messages ORDER BY rowid",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        mirrored,
        vec![(
            "writer".to_owned(),
            "operator".to_owned(),
            "Checking files now".to_owned(),
            "processed".to_owned(),
            "progress".to_owned(),
            Some("desktop-peer:writer".to_owned()),
        )]
    );
}

#[tokio::test]
async fn send_user_accepts_compact_yaml_ui_and_rejects_invalid_yaml() {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-ui-yaml','assistant','running','desktop','test','p','m','now','now')")
        .execute(&*pool)
        .await
        .unwrap();

    let tool = SendUserTool::new(pool.clone());
    let ctx = ToolExecutionContext {
        conversation_id: Some("desktop".into()),
        run_id: Some("run-ui-yaml".into()),
        ..context()
    };

    let yaml_ui = r#"
title: Kết quả kiểm tra
state:
  budget: 100
blocks:
  - type: kpi
    label: Ngân sách
    expr: budget * 2
    unit: USD
  - type: button
    label: Áp dụng
    action: Apply 200 USD
"#;
    let encoded = tool
        .execute_with_context(
            &ctx,
            json!({
                "text": "Mình tổng hợp nhanh phương án ngân sách:",
                "ui": yaml_ui,
                "final": true
            }),
        )
        .await
        .expect("send_user with YAML ui should succeed");

    let decoded = PresentMessageResult::decode(&encoded).unwrap().unwrap();
    assert_eq!(
        decoded.rich_content.fallback_text,
        "Mình tổng hợp nhanh phương án ngân sách:"
    );
    assert!(decoded.rich_content.blocks.iter().any(|b| matches!(
        b,
        RichContentBlock::UiWidget { title, .. }
            if title == "Kết quả kiểm tra"
    )));

    let err = tool
        .execute_with_context(
            &ctx,
            json!({
                "text": "Broken UI",
                "ui": "title: Bad\nblocks:\n  - type: nonexistent_widget"
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.error_code(), "send_user_invalid_ui");
}

async fn widget_pool() -> Arc<sqlx::SqlitePool> {
    let pool = test_pool().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run-1','assistant','running','desktop','test','p','m','now','now')")
        .execute(&*pool).await.unwrap();
    pool
}

#[tokio::test]
async fn standalone_object_widget_preserves_title_and_summary_without_duplicate_text() {
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone());
    let encoded = tool.execute_with_context(&context(), json!({
        "final": true,
        "ui": {
            "title": "Budget Calculator",
            "summary": "Interactive monthly seat calculator.",
            "state": { "seats": 12, "price": 20 },
            "children": [
                { "type": "slider", "state_key": "seats", "label": "Seats", "min": 1, "max": 100, "step": 1 },
                { "type": "kpi", "label": "Monthly Total", "expr": "seats * price", "format": "currency", "prefix": "$" },
                { "type": "button", "label": "Apply Quote", "action": "Approve {{seats}} seats", "style": "primary" }
            ]
        }
    })).await.unwrap();

    let decoded = PresentMessageResult::decode(&encoded).unwrap().unwrap();
    let stored: String =
        sqlx::query_scalar("SELECT text FROM user_notifications WHERE run_id='run-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(
        stored,
        "Budget Calculator\nInteractive monthly seat calculator."
    );
    assert_eq!(decoded.rich_content.fallback_text, stored);
    let [RichContentBlock::UiWidget {
        id,
        title,
        spec,
        summary,
    }] = decoded.rich_content.blocks.as_slice()
    else {
        panic!("expected just the widget");
    };
    assert!(id.starts_with("ui:"));
    assert_eq!(title, "Budget Calculator");
    assert_eq!(summary, "Interactive monthly seat calculator.");
    assert_eq!(spec["state"]["seats"], 12);
}

#[tokio::test]
async fn rich_messages_respect_turn_and_telegram_restrictions() {
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone());
    for ctx in [
        ToolExecutionContext {
            turn: TurnAuthority::Background,
            ..context()
        },
        ToolExecutionContext {
            delegation_depth: 1,
            ..context()
        },
        ToolExecutionContext {
            conversation_id: Some("telegram-dm:main:1:2".into()),
            ..context()
        },
        ToolExecutionContext {
            conversation_id: Some("channel-group".into()),
            ..context()
        },
        ToolExecutionContext {
            conversation_id: Some("inbox-sales@channel-group".into()),
            ..context()
        },
        ToolExecutionContext {
            telegram_card_dm_id: Some("card".into()),
            ..context()
        },
    ] {
        for args in [
            json!({"text":"hello", "ui":{"blocks":[{"type":"text","text":"Hi"}]}}),
            json!({"text":"Which?", "choices":["A","B"]}),
            json!({"text":"hello", "attachments":[{"path":"report.txt"}]}),
        ] {
            let err = tool.execute_with_context(&ctx, args).await.unwrap_err();
            assert_eq!(err.error_code(), "send_user_not_available", "{err}");
        }
    }
    assert_no_notifications(&pool).await;
}

async fn assert_no_notifications(pool: &sqlx::SqlitePool) {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM user_notifications WHERE run_id='run-1'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn invalid_input_is_rejected_before_sending_any_part_of_the_message() {
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone());
    for args in [
        json!({}),
        json!({"text":"   ","attachments":[]}),
        json!({"ui":[]}),
    ] {
        assert!(tool.execute_with_context(&context(), args).await.is_err());
    }
    for bad_spec in [
        json!("title: [unclosed"),
        json!({"blocks":[{"type":"text","text":"é".repeat(33_000)}]}),
        json!({}),
        json!({ "children": [{ "type": "unknown_widget" }] }),
        json!({ "children": [{ "type": "slider", "state_key": "x", "min": 50, "max": 10 }] }),
        json!({ "children": [{ "type": "button", "label": "Run", "action": "" }] }),
        json!({ "children": [{ "type": "diagram" }] }),
        json!({ "children": [{ "type": "chart", "labels": ["Q1"], "series": [] }] }),
    ] {
        let err = tool
            .execute_with_context(
                &context(),
                json!({"text":"Not delivered", "ui":bad_spec, "final":true}),
            )
            .await
            .unwrap_err();
        assert_eq!(err.error_code(), "send_user_invalid_ui", "{err}");
    }
    assert_no_notifications(&pool).await;
}

#[test]
fn charts_and_tables_validate_in_a_native_object() {
    let ui = serde_json::from_value(json!({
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
    }))
    .unwrap();
    super::build_ui_widget(ui, "Q1-Q3 revenue chart and table.").unwrap();
}

fn yaml_widget(yaml: &str, fallback: &str) -> rushdino_common::Result<RichContentBlock> {
    super::build_ui_widget(super::SendUserUi::Yaml(yaml.to_owned()), fallback)
}

#[test]
fn yaml_accepts_slack_blocks_and_body_lists() {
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
    let widget =
        yaml_widget(yaml_blocks, "Tóm tắt chi phí").expect("Slack-style YAML blocks should parse");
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
    let body_widget =
        yaml_widget(yaml_body_list, "Trạng thái sẵn sàng").expect("body list YAML should parse");
    assert!(matches!(body_widget, RichContentBlock::UiWidget { .. }));

    let bad = yaml_widget("title: Broken\nblocks: []\n", "x").unwrap_err();
    assert_eq!(bad.error_code(), "send_user_invalid_ui");
}

/// The desktop reads the same schema, so what passes here is what it draws: a value it
/// would drop is refused, and the refusal says where it sits.
#[test]
fn widgets_are_refused_for_values_the_desktop_would_drop() {
    let yaml = "blocks:\n  - type: card\n    tone: sparkly\n    children:\n      - type: badge\n        label: Late\n        tone: warning\n";
    let err = yaml_widget(yaml, "x").unwrap_err();
    assert_eq!(err.error_code(), "send_user_invalid_ui");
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
    let err = yaml_widget(&format!("blocks:\n{many}"), "x").unwrap_err();
    assert!(err.to_string().contains("; and 2 more"), "{err}");
}

#[test]
fn interactive_ui_skill_recipes_validate_and_contain_no_middots() {
    let doc = include_str!("../../../catalog/skills/interactive-ui/SKILL.md");
    assert!(
        !doc.contains('·'),
        "interactive-ui skill must not contain middle dot separators"
    );

    let mut count = 0;
    let mut rest = doc;
    while let Some((_, after)) = rest.split_once("```yaml\n") {
        let (yaml, next) = after.split_once("\n```").expect("closing yaml fence");
        rest = next;
        let idx = count;
        count += 1;

        // Exercise both the desktop YAML parser and the agent's stricter widget validation.
        let parsed = rushdino_widgets::parse_yaml(yaml)
            .unwrap_or_else(|err| panic!("recipe #{idx} failed to read: {err}\n{yaml}"));
        assert!(
            parsed.issues.is_empty(),
            "recipe #{idx}: {:?}\n{yaml}",
            parsed.issues
        );
        assert!(
            !parsed.spec.root_nodes().is_empty(),
            "recipe #{idx} read with no root nodes"
        );

        let block = yaml_widget(yaml, "Recipe fallback")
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
    assert!(
        count >= 4,
        "expected at least 4 interactive-ui YAML recipes, found {count}"
    );
}

#[tokio::test]
async fn attachments_are_immutable_scoped_and_not_sent_partially() {
    use crate::context_sources::{metadata, read_all_bounded, PIECE_MAX};
    let home = tempfile::tempdir().unwrap();
    let work = home.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let bytes = vec![0x35; PIECE_MAX + 19];
    let file = work.join("recording.mp4");
    std::fs::write(&file, &bytes).unwrap();
    std::fs::write(home.path().join("private.txt"), "private").unwrap();
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone()).with_home_dir(home.path().to_owned());
    for bad in [
        "missing.txt",
        "../private.txt",
        "https://example.org/a.png",
        "rushdino://space/personal/..%2Fprivate.txt",
    ] {
        let args = json!({
            "text": "not delivered",
            "attachments": [{"path":"recording.mp4"}, {"path":bad}]
        });
        let err = tool.execute_with_context(&context(), args).await;
        assert!(err.is_err(), "{bad}");
    }
    assert_no_notifications(&pool).await;
    let unfinished = json!({"text":"~~~txt","attachments":[{"path":"recording.mp4"}]});
    assert!(tool
        .execute_with_context(&context(), unfinished)
        .await
        .is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM context_sources")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let args = json!({"attachments":[{"path":"recording.mp4","name":"Video 01.mp4"}]});
    let sent = tool
        .execute_with_context(&context(), args.clone())
        .await
        .unwrap();
    let rich = PresentMessageResult::decode(&sent)
        .unwrap()
        .unwrap()
        .rich_content;
    let link = rich
        .fallback_text
        .strip_prefix("[Video 01.mp4](")
        .unwrap()
        .strip_suffix(')')
        .unwrap();
    let id = link.strip_prefix("rushdino://source/").unwrap();
    tool.execute_with_context(&context(), args).await.unwrap();
    let unfinished = json!({"text":"~~~txt","attachments":[{"path":"recording.mp4"}]});
    assert!(tool
        .execute_with_context(&context(), unfinished)
        .await
        .is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM context_sources")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    std::fs::remove_file(file).unwrap();
    let source = metadata(&pool, id).await.unwrap();
    assert_eq!(source.conversation_id, "desktop");
    assert_eq!(
        read_all_bounded(&pool, &source, source.size).await.unwrap(),
        bytes
    );
    let forward = json!({"attachments":[{"path":link}]});
    tool.execute_with_context(&context(), forward.clone())
        .await
        .unwrap();
    let other = ToolExecutionContext {
        operator_chat_id: Some("desktop-peer:other".into()),
        ..context()
    };
    assert!(tool.execute_with_context(&other, forward).await.is_err());
}

#[tokio::test]
async fn main_progress_widget_and_markdown_ui_keep_separate_presentations() {
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone());
    let args =
        json!({"ui":{"title":"Progress","blocks":[{"type":"kpi","label":"Open","value":3}]}});
    let sent = tool.execute_with_context(&context(), args).await.unwrap();
    let rich = PresentMessageResult::decode(&sent)
        .unwrap()
        .unwrap()
        .rich_content;
    let stored: String =
        sqlx::query_scalar("SELECT rich_content FROM user_notifications WHERE run_id='run-1'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<rushdino_common::RichContent>(&stored).unwrap(),
        rich
    );
    let text = "```ui\nblocks:\n  - {type: kpi, label: Open, value: 3}\n```";
    let sent = tool
        .execute_with_context(&context(), json!({"text":text,"final":true}))
        .await
        .unwrap();
    let rich = PresentMessageResult::decode(&sent)
        .unwrap()
        .unwrap()
        .rich_content;
    assert_eq!(rich.markdown(), text);
}

#[tokio::test]
async fn choices_send_literal_chat_replies_without_a_session_or_pending_request() {
    let tool = SendUserTool::new(widget_pool().await);
    let sent = tool.execute_with_context(&context(),json!({
        "text":"Bạn muốn chọn dự án nào?",
        "choices":[" A ",{"label":"Dự án mới","description":"Tạo từ đầu","recommended":true}],
        "final":true
    })).await.unwrap();
    let reply = PresentMessageResult::decode(&sent).unwrap().unwrap();
    let receipt: serde_json::Value = serde_json::from_str(&reply.output).unwrap();
    assert_eq!(receipt["status"], "sent");
    assert_eq!(receipt["final"], true);
    let Some(RichContentBlock::UiWidget { spec, .. }) = reply.rich_content.blocks.last() else {
        panic!("missing choices")
    };
    assert_eq!(spec["blocks"][0]["action"], json!({"send":"A"}));
    assert_eq!(spec["blocks"][1]["action"], json!({"send":"Dự án mới"}));
    assert_eq!(spec["blocks"][1]["style"], "primary");
    assert_eq!(spec["blocks"][2]["text"], "Tạo từ đầu");
}

#[tokio::test]
async fn invalid_choices_never_publish_a_question() {
    let pool = widget_pool().await;
    let tool = SendUserTool::new(pool.clone());
    for args in [
        json!({"choices":["A","B"]}),
        json!({"text":"Which?","choices":["A"]}),
        json!({"text":"Which?","choices":["A","B","C","D","E","F","G"]}),
        json!({"text":"Which?","choices":["A"," "]}),
        json!({"text":"Which?","choices":["A","{{x}}"]}),
        json!({"text":"Which?","choices":[{"label":"A","recommended":true},{"label":"B","recommended":true}]}),
        json!({"text":"Which?","choices":["A","B"],"ui":{"blocks":[]}}),
    ] {
        assert!(
            tool.execute_with_context(&context(), args.clone())
                .await
                .is_err(),
            "{args}"
        );
    }
    assert_no_notifications(&pool).await;
}
