use super::*;
use crate::tracing::{ModelIdentity, TraceStore};
use sqlx::Row;

// Protects persisted containment, deduplication, redaction, and incomplete results.
// Legacy activity text tests cannot detect any of these structural regressions.
#[tokio::test]
async fn external_events_preserve_parentage_and_partial_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&dir.path().join("test.db"))
            .await
            .unwrap(),
    );
    let store = TraceStore::new(pool.clone(), vec!["secret-value".into()], 2048, 128);
    let root = TraceContext::root(
        store,
        "external",
        ModelIdentity::default(),
        SpanStart::new(SpanKind::CodingAgentRun, "claude-code"),
    );
    let sink = CodingAgentTrace::new(root.clone(), "claude-code");
    let child = CodingAgentEvent {
        kind: CodingAgentEventKind::ToolStarted,
        tool_call_id: Some("child".into()),
        parent_tool_call_id: Some("parent".into()),
        session_id: Some("s".into()),
        name: Some("Read".into()),
        source_id: Some("message-1".into()),
        detail: Some("secret-value".into()),
        ..Default::default()
    };
    sink.record(child.clone());
    sink.record(child);
    sink.record(CodingAgentEvent {
        kind: CodingAgentEventKind::ToolFinished,
        tool_call_id: Some("child".into()),
        session_id: Some("s".into()),
        is_error: Some(false),
        ..Default::default()
    });
    sink.record(CodingAgentEvent {
        kind: CodingAgentEventKind::SubagentStarted,
        tool_call_id: Some("parent".into()),
        session_id: Some("s".into()),
        name: Some("Agent".into()),
        ..Default::default()
    });
    sink.record(CodingAgentEvent {
        kind: CodingAgentEventKind::ToolFinished,
        tool_call_id: Some("missing-start".into()),
        parent_tool_call_id: Some("parent".into()),
        session_id: Some("s".into()),
        is_error: Some(false),
        ..Default::default()
    });
    sink.close();
    root.finish_ok(None);
    let rows = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let rows = sqlx::query("SELECT * FROM trace_spans WHERE trace_id = 'external'")
                .fetch_all(pool.as_ref())
                .await
                .unwrap();
            if rows
                .iter()
                .filter(|r| r.get::<String, _>("kind") == "tool_call")
                .count()
                == 3
                && rows
                    .iter()
                    .all(|r| r.get::<String, _>("status") != "running")
            {
                break rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let child = rows
        .iter()
        .find(|r| r.get::<String, _>("name") == "Read")
        .unwrap();
    let parent = rows
        .iter()
        .find(|r| r.get::<String, _>("name") == "Agent")
        .unwrap();
    assert_eq!(
        child.get::<String, _>("parent_span_id"),
        parent.get::<String, _>("span_id")
    );
    assert_eq!(child.get::<String, _>("status"), "ok");
    assert_eq!(parent.get::<String, _>("status"), "error");
    let missing_start = rows
        .iter()
        .find(|r| r.get::<String, _>("name") == "Unobserved external tool")
        .unwrap();
    assert_eq!(
        missing_start.get::<String, _>("parent_span_id"),
        parent.get::<String, _>("span_id")
    );
    assert_eq!(missing_start.get::<String, _>("status"), "ok");
    assert!(!child
        .get::<String, _>("input_excerpt")
        .contains("secret-value"));
    let root = rows
        .iter()
        .find(|r| r.get::<String, _>("span_id") == root.span_id)
        .unwrap();
    assert!(root.get::<String, _>("attributes_json").contains("partial"));
    assert_eq!(
        rows.iter()
            .filter(|r| r.get::<String, _>("name") == "coding_agent.event")
            .count(),
        4
    );
}

#[tokio::test]
async fn tracking_capacity_does_not_discard_admitted_tool_results() {
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&dir.path().join("test.db"))
            .await
            .unwrap(),
    );
    let store = TraceStore::new(pool.clone(), vec![], 2048, 20_000);
    let root = TraceContext::root(
        store,
        "capacity",
        ModelIdentity::default(),
        SpanStart::new(SpanKind::CodingAgentRun, "pi"),
    );
    let sink = CodingAgentTrace::new(root.clone(), "pi");
    for index in 0..MAX_CALLS {
        sink.record(CodingAgentEvent {
            kind: CodingAgentEventKind::ToolStarted,
            tool_call_id: Some(index.to_string()),
            name: Some(format!("tool-{index}")),
            ..Default::default()
        });
    }
    sink.record(CodingAgentEvent {
        kind: CodingAgentEventKind::ToolFinished,
        tool_call_id: Some("0".into()),
        is_error: Some(false),
        ..Default::default()
    });
    sink.record(CodingAgentEvent {
        kind: CodingAgentEventKind::WorkItem,
        name: Some("work-at-capacity".into()),
        ..Default::default()
    });
    sink.close();
    root.finish_ok(None);
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let closed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE trace_id = 'capacity' AND kind = 'coding_agent_run' AND status = 'ok'").fetch_one(pool.as_ref()).await.unwrap();
            if closed == 1 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    let status: String = sqlx::query_scalar(
        "SELECT status FROM trace_spans WHERE trace_id = 'capacity' AND name = 'tool-0'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(status, "ok");
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE trace_id = 'capacity' AND json_extract(attributes_json, '$.name') = 'work-at-capacity'").fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(items, 1);
}
