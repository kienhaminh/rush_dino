use super::super::BOARD_ACK;
use super::*;

fn call(tool: &str, output: Value) -> ToolTimingRecord {
    ToolTimingRecord {
        tool_call_id: "id".into(),
        tool_name: tool.into(),
        arguments: json!({"url":"https://unused.example/secret"}),
        result: spotlight::wrap(tool, &serde_json::to_string_pretty(&output).unwrap()),
        is_error: false,
        duration_ms: 0,
        span_id: None,
    }
}

#[test]
fn board_ack_retains_web_evidence_without_claiming_search_hits_were_read() {
    let search = call(
        "web_search",
        json!({"searches":[
            {"query":"private query","results":[{"url":"https://example.com/a","title":"duplicate"}]},
            {"error":"private error"},
            {"results":[{"url":"https://example.com/b?v=1","title":"Story"}]}
        ]}),
    );
    let page = call(
        "web_fetch",
        json!({"url":"https://example.com/a","status":200,"text":"Evidence"}),
    );
    let draft = private_draft(BOARD_ACK.into(), &[search, page]).unwrap();
    assert!(draft.starts_with("<outside-content "));
    assert!(draft.contains("Evidence") && draft.contains("Story"));
    assert!(draft.contains("https://example.com/b?v=1"));
    assert_eq!(draft.matches("https://example.com/a").count(), 1);
    assert!(draft.find("web_fetch").unwrap() < draft.find("web_search").unwrap());
    for excluded in [BOARD_ACK, "private", "duplicate", "unused.example"] {
        assert!(!draft.contains(excluded));
    }
}

#[test]
fn failed_and_private_results_do_not_create_a_draft() {
    let mut failed = call(
        "web_search",
        json!({"results":[{"url":"https://example.com"}]}),
    );
    failed.is_error = true;
    let calls = [
        failed,
        call(
            "web_fetch",
            json!({"status":404,"text":"Oops","url":"https://example.com"}),
        ),
        call(
            "web_fetch",
            json!({"status":200,"error":"too large","url":"https://example.com"}),
        ),
        call("mail", json!({"results":[{"url":"https://example.com"}]})),
        call(
            "web_search",
            json!({"results":[{"url":"https://a:b@example.com"},
            {"url":"https://example.com?access_token=private"},{"url":"file:///private"},
            {"url":"http://127.0.0.1"},{"url":"https://example.com/#access_token=private"},
            {"url":"https://example.com/?pwd=secret"},{"url":"https://example.com/?code=secret"},
            {"url":"https://private.local/"}]}),
        ),
    ];
    assert!(private_draft(BOARD_ACK.into(), &calls).is_none());
}

#[test]
fn bounded_search_results_leave_markdown_draft_intact() {
    let original = "[Report](https://example.com/original)";
    let hits: Vec<_> = (0..20)
        .map(|i| json!({"url":format!("https://example.com/{i}"),"title":"â".repeat(1000)}))
        .collect();
    let draft = private_draft(
        original.into(),
        &[call("web_search", json!({"results":hits}))],
    )
    .unwrap();
    assert!(draft.starts_with(original));
    assert_eq!(draft.matches("web_search").count(), MAX_SOURCES);
    assert!(draft.len() < MAX_BYTES + original.len() + 256);
}

#[tokio::test]
async fn only_an_unsteered_run_with_one_coordinator_passes_its_draft() {
    use crate::conversation::ConversationManager;
    use crate::conversation_completion::{TranscriptPolicy, TurnCompletion};
    use rushdino_common::models::{Message, Role};
    use std::sync::Arc;

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let manager = ConversationManager::new(pool.clone());
    let db = pool.as_ref();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at)
        VALUES('steered','assistant','running','desktop','desktop','test','original','provider','model','now','now')")
        .execute(db).await.unwrap();
    manager
        .save_message_idempotent(
            "desktop",
            &Message::new("steer", Role::User, "unrelated request"),
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES('steered','request','steer')")
        .execute(db).await.unwrap();
    for (id, run) in [
        ("a", "steered"),
        ("b", "multiple"),
        ("c", "multiple"),
        ("d", "single"),
    ] {
        sqlx::query(
            "INSERT INTO tasks(task_id,source_key,objective_key,origin,created_by,assignee_bot_id,
            execution_conversation_id,goal,coordinator_run_id,status)
            VALUES(?1,?1,'coordinate','{}','main','main',?1,'goal',?2,'waiting')",
        )
        .bind(id)
        .bind(run)
        .execute(db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO task_handoffs(task_id,revision) VALUES(?,1)")
            .bind(id)
            .execute(db)
            .await
            .unwrap();
    }
    for run in ["steered", "multiple", "single"] {
        manager
            .complete_turn(
                "desktop",
                TurnCompletion {
                    notification_run: Some(run),
                    board_draft: Some("private draft and sources"),
                    run_output: None,
                    opening_ids: &[],
                    messages: &[],
                    transcript: TranscriptPolicy::Preserve,
                },
            )
            .await
            .unwrap();
    }
    let recipients: Vec<String> =
        sqlx::query_scalar("SELECT task_id FROM task_handoffs WHERE draft IS NOT NULL")
            .fetch_all(db)
            .await
            .unwrap();
    assert_eq!(recipients, ["d"]);
}
