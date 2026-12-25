use rushdino_common::test_db::memory_pool;

use crate::{
    extractor::AnchorExtractor,
    map_builder::{build_context_map, InMemoryGraph},
    query::{expand_node, inspect_nodes, search_context_map, ExpandMode},
    store::{
        get_snapshot, save_snapshot, sync_bot_task_in, sync_derived_record_in,
        sync_task_evidence_in, sync_task_note_in, sync_task_wait_in, upsert_edge_in,
        upsert_node_in, DerivedRecordGraphRecord, MapSnapshotRecord, TaskGraphRecord,
        TaskNoteGraphRecord, TaskWaitGraphRecord,
    },
    types::{
        task_node_id, EdgeClass, EdgeProvenance, MapConfig, MapManifest, NodeKind, NodeLayer,
        ScopeKind, UpsertEdge, UpsertNode, ViewerScope, WakeBuildInput, ALGO_VERSION,
    },
};

#[tokio::test]
async fn inspect_expand_find_respect_scope_and_log_telemetry() {
    let pool = memory_pool().await.unwrap();
    let extractor = AnchorExtractor::default();
    let now = "2026-12-18T03:00:00Z";

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query(
        "INSERT INTO bot_tasks (id, title, description, status, priority, assigned_agent, created_by, created_at, updated_at)
         VALUES ('T-11', 'Split prefix_ephemeral', 'Move dynamic board out', 'in_progress', 'high', 'reviewer', 'main', ?1, ?1),
                ('T-14', 'Stabilize TurnContext cache', 'In crates/agent/src/engine/bootstrap.rs', 'in_progress', 'high', 'coder', 'main', ?1, ?1)",
    )
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();

    sync_bot_task_in(
        &mut tx,
        &TaskGraphRecord {
            id: "T-11".into(),
            title: "Split prefix_ephemeral".into(),
            description: "Move dynamic board out".into(),
            status: "in_progress".into(),
            assigned_agent: Some("reviewer".into()),
            parent_id: None,
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: None,
            areas: vec!["agent".into()],
            labels: vec![],
            mission_id: None,
            created_at: now.into(),
            updated_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_bot_task_in(
        &mut tx,
        &TaskGraphRecord {
            id: "T-14".into(),
            title: "Stabilize TurnContext cache".into(),
            description: "In crates/agent/src/engine/bootstrap.rs".into(),
            status: "in_progress".into(),
            assigned_agent: Some("coder".into()),
            parent_id: None,
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: None,
            areas: vec!["agent".into()],
            labels: vec![],
            mission_id: None,
            created_at: now.into(),
            updated_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_task_wait_in(
        &mut tx,
        &TaskWaitGraphRecord {
            task_id: "T-14".into(),
            owner: "coder".into(),
            waiting_for: "reviewer".into(),
            dependency_id: Some("T-11".into()),
            review_id: None,
            reason: "Waiting for prefix split".into(),
            state: "waiting".into(),
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO bot_task_notes (id, task_id, author, body, kind, created_at)
         VALUES ('N-14', 'T-14', 'main', 'Keep cache breakpoint intact', 'comment', ?1)",
    )
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    sync_task_note_in(
        &mut tx,
        &TaskNoteGraphRecord {
            id: "N-14".into(),
            task_id: "T-14".into(),
            author: "main".into(),
            body: "Keep cache breakpoint intact".into(),
            kind: "comment".into(),
            reply_to_note_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_task_evidence_in(
        &mut tx,
        "T-14",
        &["https://github.com/kienhaminh/rush_dino/pull/42".into()],
        &[],
        ScopeKind::Team,
        "",
        now,
    )
    .await
    .unwrap();

    // Private bot memory belonging to `reviewer` that `coder` must NOT inspect/expand/find
    sync_derived_record_in(
        &mut tx,
        &DerivedRecordGraphRecord {
            id: "M-secret".into(),
            kind: "memory".into(),
            subject: "secret".into(),
            memory_scope: "bot:reviewer".into(),
            tier: "short_term".into(),
            text: "Secret reviewer note about bootstrap.rs".into(),
            status: "active".into(),
            evidence: vec![],
            team_delivery_eligible: false,
            supersedes_id: None,
            created_at: now.into(),
            updated_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    // Add an edge from T-14 to M-secret to verify scope filtering blocks it
    upsert_node_in(
        &mut tx,
        &UpsertNode {
            id: "note:N-secret".into(),
            kind: NodeKind::Note,
            layer: NodeLayer::Operational,
            summary: "Reviewer private note".into(),
            status: Some("comment".into()),
            owner_bot: Some("reviewer".into()),
            scope_kind: ScopeKind::Bot,
            scope_id: "reviewer".into(),
            mission_id: None,
            event_at: now.into(),
            updated_at: now.into(),
        },
    )
    .await
    .unwrap();
    upsert_edge_in(
        &mut tx,
        &UpsertEdge {
            src: "note:N-secret".into(),
            dst: task_node_id("T-14"),
            rel: "note_on".into(),
            edge_class: EdgeClass::Structural,
            weight: 0.75,
            provenance: EdgeProvenance::DbFk,
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    tx.commit().await.unwrap();

    let viewer = ViewerScope::team("coder");
    let built = build_context_map(
        &pool,
        &WakeBuildInput {
            event_key: "ev:q1".into(),
            viewer_bot: "coder".into(),
            trigger_node_id: Some("task:T-14".into()),
            trigger_text: "Stabilize TurnContext cache".into(),
            mission_id: None,
            now_rfc3339: now.into(),
            memory_seed_ids: vec![],
        },
        &viewer,
        &MapConfig::default(),
    )
    .await
    .unwrap();
    save_snapshot(
        &pool,
        &MapSnapshotRecord {
            event_key: "ev:q1".into(),
            bot_id: "coder".into(),
            algo_version: ALGO_VERSION.to_owned(),
            rendered_text: built.rendered_text,
            manifest: built.manifest,
            token_estimate: built.token_estimate,
            build_us: built.build_us,
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    // 1. Inspect: T-14 ok with full notes, M-secret and missing behave identically
    let insp = inspect_nodes(
        &pool,
        &[
            "task:T-14".to_owned(),
            "mem:M-secret".to_owned(),
            "task:missing".to_owned(),
        ],
        &viewer,
        Some("ev:q1"),
    )
    .await
    .unwrap();
    assert_eq!(insp.items.len(), 3);
    assert_eq!(insp.items[0].status, "ok");
    let detail_str = insp.items[0].detail.as_ref().unwrap().to_string();
    assert!(detail_str.contains("Keep cache breakpoint intact"));
    assert_eq!(insp.items[1].status, "not_found_or_out_of_scope");
    assert_eq!(insp.items[2].status, "not_found_or_out_of_scope");

    // Cap > 5 rejected
    let too_many: Vec<String> = (0..6).map(|i| format!("task:{i}")).collect();
    assert!(inspect_nodes(&pool, &too_many, &viewer, None)
        .await
        .is_err());

    // 2. Expand: causes of T-14 finds T-11; effects of T-11 finds T-14; private note never appears
    let causes = expand_node(
        &pool,
        "task:T-14",
        ExpandMode::Causes,
        1,
        &viewer,
        Some("ev:q1"),
    )
    .await
    .unwrap();
    assert!(causes.found);
    assert!(causes.token_estimate <= 450);
    assert!(causes.node_ids.contains(&"task:T-11".to_owned()));
    assert!(!causes.node_ids.contains(&"note:N-secret".to_owned()));

    let effects = expand_node(&pool, "task:T-11", ExpandMode::Effects, 1, &viewer, None)
        .await
        .unwrap();
    assert!(effects.node_ids.contains(&"task:T-14".to_owned()));

    // 3. Find: finds T-14 & T-11, excludes secret reviewer nodes
    let found = search_context_map(&pool, "bootstrap prefix", Some(5), &viewer, Some("ev:q1"))
        .await
        .unwrap();
    assert!(found.token_estimate <= 550);
    assert!(found.node_ids.contains(&"task:T-14".to_owned()));
    assert!(!found.node_ids.contains(&"mem:M-secret".to_owned()));
    assert!(!found.node_ids.contains(&"note:N-secret".to_owned()));

    // 4. Telemetry recorded inspect, map_hit, expand, find
    let signals: Vec<String> = sqlx::query_scalar(
        "SELECT signal_kind FROM kg_map_telemetry WHERE event_key = 'ev:q1' ORDER BY signal_kind",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(signals.contains(&"inspect".to_owned()));
    assert!(signals.contains(&"map_hit".to_owned()));
    assert!(signals.contains(&"expand".to_owned()));
    assert!(signals.contains(&"find".to_owned()));
}

#[tokio::test]
async fn search_context_map_matches_vietnamese_uppercase_in_long_task_description() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let now = "2026-12-20T00:00:00Z";
    let long_desc = format!(
        "{} Đồng bộ ngữ cảnh cho các bot khi wake up.",
        "x".repeat(200)
    );
    sqlx::query(
        "INSERT INTO bot_tasks (id, title, description, status, priority, assigned_agent, created_by, created_at, updated_at)
         VALUES ('T-vn', 'Short title', ?1, 'in_progress', 'high', 'coder', 'main', ?2, ?2)",
    )
    .bind(&long_desc)
    .bind(now)
    .execute(&pool)
    .await
    .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    sync_bot_task_in(
        &mut conn,
        &TaskGraphRecord {
            id: "T-vn".into(),
            title: "Short title".into(),
            description: long_desc,
            status: "in_progress".into(),
            assigned_agent: Some("coder".into()),
            parent_id: None,
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: None,
            areas: vec![],
            labels: vec![],
            mission_id: None,
            created_at: now.into(),
            updated_at: now.into(),
        },
        &AnchorExtractor::default(),
    )
    .await
    .unwrap();
    drop(conn);

    let viewer = ViewerScope::team("coder");
    let found = search_context_map(&pool, "ĐỒNG BỘ ngữ cảnh", Some(5), &viewer, None)
        .await
        .unwrap();
    assert!(
        found.node_ids.contains(&"task:T-vn".to_owned()),
        "expected task:T-vn for Vietnamese uppercase query: {:?}",
        found.node_ids
    );

    let single = search_context_map(&pool, "ĐỒNG", Some(5), &viewer, None)
        .await
        .unwrap();
    assert!(
        single.node_ids.contains(&"task:T-vn".to_owned()),
        "expected task:T-vn for single-word Vietnamese uppercase query: {:?}",
        single.node_ids
    );

    sqlx::query("UPDATE bot_tasks SET description = ?1 WHERE id = 'T-vn'")
        .bind(format!("{} ĐỒNG BỘ", "x".repeat(200)))
        .execute(&pool)
        .await
        .unwrap();
    let lower_against_upper = search_context_map(&pool, "đồng bộ", Some(5), &viewer, None)
        .await
        .unwrap();
    assert!(
        lower_against_upper
            .node_ids
            .contains(&"task:T-vn".to_owned()),
        "expected task:T-vn for lowercase Vietnamese query against uppercase body: {:?}",
        lower_against_upper.node_ids
    );
}

#[tokio::test]
async fn load_cached_refreshes_when_kg_meta_version_bumps() {
    let dir = std::env::temp_dir().join(format!("rushdino-kg-cache-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("test.sqlite");
    let pool = rushdino_common::test_db::file_pool(&db_path).await.unwrap();
    let now = "2026-12-20T00:00:00Z";

    let g1 = InMemoryGraph::load_cached(&pool).await.unwrap();
    let g2 = InMemoryGraph::load_cached(&pool).await.unwrap();
    assert!(std::sync::Arc::ptr_eq(&g1, &g2), "expected cache hit");

    let mut conn = pool.acquire().await.unwrap();
    upsert_node_in(
        &mut conn,
        &UpsertNode {
            id: "task:T-cache".into(),
            kind: NodeKind::Task,
            layer: NodeLayer::Operational,
            summary: "Cache invalidation check".into(),
            status: Some("in_progress".into()),
            owner_bot: Some("coder".into()),
            scope_kind: ScopeKind::Team,
            scope_id: String::new(),
            mission_id: None,
            event_at: now.into(),
            updated_at: now.into(),
        },
    )
    .await
    .unwrap();
    drop(conn);

    let g3 = InMemoryGraph::load_cached(&pool).await.unwrap();
    assert!(
        !std::sync::Arc::ptr_eq(&g1, &g3),
        "expected cache invalidation after kg_nodes insert"
    );
    assert!(g3.node("task:T-cache").is_some());

    pool.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn prune_map_history_deletes_old_rows_and_keeps_recent() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-25T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let old = "2026-11-01T00:00:00Z";
    let recent = "2026-12-24T00:00:00Z";

    for (ev, ts) in [("ev:old", old), ("ev:new", recent)] {
        save_snapshot(
            &pool,
            &MapSnapshotRecord {
                event_key: ev.into(),
                bot_id: "coder".into(),
                algo_version: ALGO_VERSION.into(),
                rendered_text: "## Context Map".into(),
                manifest: MapManifest::default(),
                token_estimate: 5,
                build_us: 10,
                created_at: ts.into(),
            },
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO kg_map_telemetry (id, event_key, bot_id, signal_kind, created_at)
             VALUES (?1, ?2, 'coder', 'map_hit', ?3)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(ev)
        .bind(ts)
        .execute(&pool)
        .await
        .unwrap();
    }

    let (snaps_deleted, tel_deleted) = crate::prune_map_history(&pool, 14, now).await.unwrap();
    assert_eq!((snaps_deleted, tel_deleted), (1, 1));
    assert!(get_snapshot(&pool, "ev:old", "coder")
        .await
        .unwrap()
        .is_none());
    assert!(get_snapshot(&pool, "ev:new", "coder")
        .await
        .unwrap()
        .is_some());
}
