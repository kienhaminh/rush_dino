use super::*;
use rushdino_common::models::{Message, Role};

#[test]
fn captures_request_groups_without_reconstructing_history() {
    let request = ChatRequest {
        messages: vec![
            Message::new("1", Role::User, "hello"),
            Message::new("2", Role::Tool, "tool output"),
            Message {
                is_ephemeral: Some(true),
                ..Message::new("3", Role::User, "attached")
            },
        ],
        system_layers: Some(vec![
            "system".into(),
            "workspace".into(),
            "## User Preferences\npreferences".into(),
        ]),
        ..serde_json::from_value(serde_json::json!({"messages": []})).unwrap()
    };
    let snapshot = RequestContext::capture(&request, |text, _| (text.into(), false));
    assert_eq!(snapshot.sections[0].content, "system");
    assert_eq!(snapshot.sections[1].content, "workspace");
    assert!(snapshot.sections[2].content.contains("preferences"));
    assert!(snapshot.sections[4].content.contains("hello"));
    assert!(snapshot.sections[5].content.contains("attached"));
    assert!(snapshot.sections[6].content.contains("tool output"));
}

#[test]
fn redacts_before_truncation_and_bounds_total_content() {
    let redactor = super::super::redact::ExcerptRedactor::new(vec!["secret-value".into()], 4096);
    let request = ChatRequest {
        messages: vec![Message::new(
            "1",
            Role::User,
            format!("secret-value {}", "é".repeat(MAX_CONTEXT_BYTES)),
        )],
        ..serde_json::from_value(serde_json::json!({"messages": []})).unwrap()
    };
    let snapshot = RequestContext::capture(&request, |text, limit| {
        redactor.redact_with_limit(text, limit)
    });
    let content = &snapshot.sections[4].content;
    assert!(!content.contains("secret-value"));
    assert!(content.contains("[REDACTED:credential]"));
    assert!(snapshot.sections[4].truncated);
    assert!(
        snapshot
            .sections
            .iter()
            .map(|s| s.content.len())
            .sum::<usize>()
            <= MAX_CONTEXT_BYTES
    );
}

#[tokio::test]
async fn persisted_context_is_trace_scoped_and_deleted_with_its_span() {
    use super::super::{
        context::LlmTiming, LlmCall, Purpose, SpanStatus, TraceContext, TraceStore,
    };
    use std::{sync::Arc, time::Duration};
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::init_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let store = TraceStore::new(pool.clone(), vec!["private-secret".into()], 2000, 32);
    let trace = TraceContext::new(store, "context", None, "openai", "fixture", "apikey", None);
    let request: ChatRequest = serde_json::from_value(serde_json::json!({"messages": []})).unwrap();
    let mut request = request;
    request
        .messages
        .push(Message::new("user", Role::User, "private-secret hello"));
    assert!(LlmCall::start(&request, Purpose::Chat)
        .with_context(&request, None)
        .context
        .is_none());
    trace.record_llm_call(
        &LlmCall::start(&request, Purpose::Chat).with_context(&request, Some(&trace)),
        "answer",
        &Default::default(),
        LlmTiming {
            duration_ms: 10,
            ttft_ms: Some(2),
        },
        SpanStatus::Ok,
        None,
    );
    let (trace_id, span_id): (String, String) =
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(row) = sqlx::query_as(
                    "SELECT trace_id, span_id FROM trace_spans WHERE kind = 'llm_call' LIMIT 1",
                )
                .fetch_optional(pool.as_ref())
                .await
                .unwrap()
                {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    let saved = get_request_context(&pool, &trace_id, &span_id)
        .await
        .unwrap()
        .unwrap();
    assert!(saved.sections[4]
        .content
        .contains("[REDACTED:credential] hello"));
    assert!(get_request_context(&pool, "wrong-trace", &span_id)
        .await
        .unwrap()
        .is_none());
    sqlx::query("DELETE FROM trace_spans WHERE span_id = ?")
        .bind(&span_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_request_contexts")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 0);
}
