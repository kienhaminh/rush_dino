use super::{build_tree, get_spans, list_roots, TraceListFilter};

#[tokio::test]
async fn terminal_runtime_stops_stale_request_roots_without_rewriting_span_evidence() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("traces.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    for (id, state, kind, extra_run, span_status, expected) in [
        ("done", "completed", "request", false, "running", "ok"),
        ("failed", "failed", "request", false, "running", "error"),
        ("aborted", "aborted", "request", false, "running", "error"),
        (
            "waiting",
            "awaiting_approval",
            "request",
            false,
            "running",
            "running",
        ),
        (
            "ambiguous",
            "completed",
            "request",
            true,
            "running",
            "running",
        ),
        (
            "other-kind",
            "completed",
            "tool_call",
            false,
            "running",
            "running",
        ),
        ("recorded", "completed", "request", false, "error", "error"),
    ] {
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,trace_id,created_at,updated_at,completed_at) VALUES(?,'assistant',?,'test','test','test',?,'2026-11-05T00:00:00Z','2026-11-05T00:00:02Z','2026-11-05T00:00:02Z')").bind(id).bind(state).bind(id).execute(&pool).await.unwrap();
        if extra_run {
            sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,trace_id,created_at,updated_at) VALUES('another','assistant','running','test','test','test',?,'2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").bind(id).execute(&pool).await.unwrap();
        }
        for (suffix, parent, status) in [
            ("root", None, span_status),
            ("resumed", None, span_status),
            ("child", Some(format!("{id}-root")), "running"),
        ] {
            sqlx::query("INSERT INTO trace_spans(span_id,trace_id,parent_span_id,kind,name,status,started_at,created_at) VALUES(?,?,?,?,?,?, '2026-11-05T00:00:00Z','2026-11-05T00:00:00Z')").bind(format!("{id}-{suffix}")).bind(id).bind(parent).bind(kind).bind(suffix).bind(status).execute(&pool).await.unwrap();
        }
        let spans = get_spans(&pool, id).await.unwrap();
        let root = build_tree(spans.clone()).unwrap();
        assert_eq!(root.span.status, expected, "{id}");
        for root in spans.iter().filter(|s| s.parent_span_id.is_none()) {
            assert_eq!(root.status, expected, "{id}");
            if span_status == "running" && expected != "running" {
                assert_eq!(root.duration_ms, Some(2000));
                assert_eq!(root.ended_at.as_deref(), Some("2026-11-05T00:00:02Z"));
            }
        }
        assert_eq!(
            spans
                .iter()
                .find(|s| s.parent_span_id.is_some())
                .unwrap()
                .status,
            "running",
            "unfinished tools are not asserted successful"
        );
        let (items, total) = list_roots(
            &pool,
            &TraceListFilter {
                status: Some(expected.into()),
                limit: 200,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            items.iter().filter(|s| s.trace_id == id).count(),
            2,
            "list/detail agree for {id}"
        );
        assert_eq!(items.len() as i64, total);
        let persisted: String =
            sqlx::query_scalar("SELECT status FROM trace_spans WHERE span_id=?")
                .bind(format!("{id}-root"))
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(persisted, span_status);
    }
}
