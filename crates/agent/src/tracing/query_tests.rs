use super::{build_tree, get_spans, list_roots, TraceListFilter};

#[tokio::test]
async fn terminal_runtime_stops_stale_request_roots_without_rewriting_span_evidence() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("traces.db"))
        .await
        .unwrap();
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

#[tokio::test]
async fn service_filters_match_one_association_and_preserve_pagination() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    for (account, service, identity) in [("a", "telegram", "tg-a"), ("b", "discord", "dc-b")] {
        sqlx::query("INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES(?,?,?)")
            .bind(account).bind(service).bind(identity).execute(&pool).await.unwrap();
    }
    for id in ["one", "two", "untagged"] {
        sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,agent_id,started_at,created_at) VALUES(?,?,'request','test','ok','agent','2026-11-05','2026-11-05')")
            .bind(id).bind(id).execute(&pool).await.unwrap();
    }
    for (trace, account, service, identity) in [
        ("one", "a", "telegram", "tg-a"),
        ("one", "b", "discord", "dc-b"),
        ("two", "a", "telegram", "tg-a"),
    ] {
        sqlx::query("INSERT INTO trace_bot_services(trace_id,account_id,service_key,service_identity_id) VALUES(?,?,?,?)")
            .bind(trace).bind(account).bind(service).bind(identity).execute(&pool).await.unwrap();
    }
    let mut filter = TraceListFilter {
        service_identity_id: Some("tg-a".into()),
        agent_id: Some("agent".into()),
        limit: 1,
        ..Default::default()
    };
    let (first, total) = list_roots(&pool, &filter).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(first.len(), 1);
    filter.offset = 1;
    let (second, total) = list_roots(&pool, &filter).await.unwrap();
    assert_eq!(total, 2);
    assert_ne!(first[0].trace_id, second[0].trace_id);
    let one = first
        .iter()
        .chain(&second)
        .find(|root| root.trace_id == "one")
        .unwrap();
    assert_eq!(one.bot_services.len(), 2);
    assert_eq!(
        super::get_bot_services(&pool, "one").await.unwrap(),
        one.bot_services
    );
    filter.service_key = Some("discord".into());
    assert_eq!(list_roots(&pool, &filter).await.unwrap().1, 0);
    filter.service_identity_id = None;
    filter.offset = 0;
    let (discord, total) = list_roots(&pool, &filter).await.unwrap();
    assert_eq!(total, 1);
    assert_eq!(discord[0].trace_id, "one");
    filter.service_key = None;
    filter.limit = 10;
    let (all, total) = list_roots(&pool, &filter).await.unwrap();
    assert_eq!(total, 3);
    assert!(all
        .iter()
        .find(|r| r.trace_id == "untagged")
        .unwrap()
        .bot_services
        .is_empty());
}
