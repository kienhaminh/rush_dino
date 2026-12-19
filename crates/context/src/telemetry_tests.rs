use rushdino_common::test_db::memory_pool;

use crate::{
    store::{
        record_telemetry, save_snapshot, upsert_edge_in, upsert_node_in, MapSnapshotRecord,
        TelemetryRecord,
    },
    telemetry::{analyze_anchor_noise, maintain_context_graph, record_map_access_telemetry},
    types::{
        EdgeClass, EdgeProvenance, MapManifest, NodeKind, ScopeKind, TelemetrySignal, UpsertEdge,
        UpsertNode, ViewerScope, ALGO_VERSION,
    },
};

#[tokio::test]
async fn passive_map_miss_diagnoses_all_cut_reasons_and_hits() {
    let pool = memory_pool().await.unwrap();
    let now = "2026-12-18T03:00:00Z";
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    for (id, kind, status, sk, sid, non_transmissive) in [
        (
            "msg:seed",
            NodeKind::Msg,
            Some("request"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "task:in_map",
            NodeKind::Task,
            Some("in_progress"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "task:below",
            NodeKind::Task,
            Some("in_progress"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "task:decayed",
            NodeKind::Task,
            Some("completed"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "anchor:hub",
            NodeKind::Anchor,
            None,
            ScopeKind::Team,
            "",
            true,
        ),
        (
            "task:behind_hub",
            NodeKind::Task,
            Some("in_progress"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "task:island",
            NodeKind::Task,
            Some("in_progress"),
            ScopeKind::Team,
            "",
            false,
        ),
        (
            "mem:secret",
            NodeKind::Mem,
            Some("active"),
            ScopeKind::Bot,
            "reviewer",
            false,
        ),
    ] {
        upsert_node_in(
            &mut tx,
            &UpsertNode {
                id: id.into(),
                kind,
                layer: kind.default_layer(),
                summary: format!("Node {id}"),
                status: status.map(str::to_owned),
                owner_bot: None,
                scope_kind: sk,
                scope_id: sid.into(),
                mission_id: None,
                event_at: now.into(),
                updated_at: now.into(),
            },
        )
        .await
        .unwrap();
        if non_transmissive {
            sqlx::query("UPDATE kg_nodes SET non_transmissive = 1, degree = 40 WHERE id = ?1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }

    for (src, dst, rel) in [
        ("msg:seed", "task:in_map", "spawned_by"),
        ("msg:seed", "task:below", "mentions"),
        ("msg:seed", "task:decayed", "mentions"),
        ("msg:seed", "anchor:hub", "mentions"),
        ("anchor:hub", "task:behind_hub", "mentions"),
        ("msg:seed", "mem:secret", "mentions"),
    ] {
        upsert_edge_in(
            &mut tx,
            &UpsertEdge {
                src: src.into(),
                dst: dst.into(),
                rel: rel.into(),
                edge_class: EdgeClass::Anchor,
                weight: 0.45,
                provenance: EdgeProvenance::Extractor,
                created_at: now.into(),
            },
        )
        .await
        .unwrap();
    }
    // Keep hub marked non_transmissive after upsert_edge_in adjusted its degree
    sqlx::query("UPDATE kg_nodes SET non_transmissive = 1, degree = 40 WHERE id = 'anchor:hub'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    save_snapshot(
        &pool,
        &MapSnapshotRecord {
            event_key: "ev:t1".into(),
            bot_id: "coder".into(),
            algo_version: ALGO_VERSION.into(),
            rendered_text: "## Context Map".into(),
            manifest: MapManifest {
                algo_version: ALGO_VERSION.into(),
                seed_ids: vec!["msg:seed".into()],
                node_ids: vec!["msg:seed".into(), "task:in_map".into()],
                edges: vec![],
                scores: vec![("task:below".into(), 0.004)],
                suppressed_ids: vec![],
                unexpanded_counts: vec![],
            },
            token_estimate: 10,
            build_us: 100,
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    let viewer = ViewerScope::team("coder");

    // 1. Hit
    let hit = record_map_access_telemetry(&pool, "ev:t1", "coder", "task:in_map", &viewer)
        .await
        .unwrap();
    assert!(hit.recorded);
    assert_eq!(hit.signal, Some(TelemetrySignal::MapHit));
    assert_eq!(hit.shortest_hops, Some(0));

    // 2. Miss: below_threshold
    let below = record_map_access_telemetry(&pool, "ev:t1", "coder", "task:below", &viewer)
        .await
        .unwrap();
    assert_eq!(below.signal, Some(TelemetrySignal::MapMiss));
    assert_eq!(below.cut_reason.as_deref(), Some("below_threshold"));
    assert_eq!(below.shortest_hops, Some(1));

    // 3. Miss: decayed
    let decayed = record_map_access_telemetry(&pool, "ev:t1", "coder", "task:decayed", &viewer)
        .await
        .unwrap();
    assert_eq!(decayed.cut_reason.as_deref(), Some("decayed"));

    // 4. Miss: hub_blocked
    let hub = record_map_access_telemetry(&pool, "ev:t1", "coder", "task:behind_hub", &viewer)
        .await
        .unwrap();
    assert_eq!(hub.cut_reason.as_deref(), Some("hub_blocked"));
    assert_eq!(hub.shortest_hops, Some(2));

    // 5. Miss: disconnected
    let disconn = record_map_access_telemetry(&pool, "ev:t1", "coder", "task:island", &viewer)
        .await
        .unwrap();
    assert_eq!(disconn.cut_reason.as_deref(), Some("disconnected"));
    assert_eq!(disconn.shortest_hops, None);

    // 6. Miss: scope_blocked
    let scoped = record_map_access_telemetry(&pool, "ev:t1", "coder", "mem:secret", &viewer)
        .await
        .unwrap();
    assert_eq!(scoped.cut_reason.as_deref(), Some("scope_blocked"));
}

#[tokio::test]
async fn maintain_context_graph_flags_noisy_anchors_and_synthesizes_semantic_edges() {
    let pool = memory_pool().await.unwrap();
    let now = "2026-12-18T03:00:00Z";
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    for (id, kind, summary) in [
        ("anchor:noisy", NodeKind::Anchor, "noisy.lock"),
        ("anchor:useful", NodeKind::Anchor, "bootstrap.rs"),
        ("task:noisy_a", NodeKind::Task, "Task A"),
        ("task:useful_b", NodeKind::Task, "Task B"),
    ] {
        upsert_node_in(
            &mut tx,
            &UpsertNode {
                id: id.into(),
                kind,
                layer: kind.default_layer(),
                summary: summary.into(),
                status: Some("in_progress".into()),
                owner_bot: None,
                scope_kind: ScopeKind::Team,
                scope_id: String::new(),
                mission_id: None,
                event_at: now.into(),
                updated_at: now.into(),
            },
        )
        .await
        .unwrap();
    }

    upsert_edge_in(
        &mut tx,
        &UpsertEdge {
            src: "task:noisy_a".into(),
            dst: "anchor:noisy".into(),
            rel: "mentions".into(),
            edge_class: EdgeClass::Anchor,
            weight: 0.45,
            provenance: EdgeProvenance::Extractor,
            created_at: now.into(),
        },
    )
    .await
    .unwrap();
    upsert_edge_in(
        &mut tx,
        &UpsertEdge {
            src: "task:useful_b".into(),
            dst: "anchor:useful".into(),
            rel: "mentions".into(),
            edge_class: EdgeClass::Anchor,
            weight: 0.45,
            provenance: EdgeProvenance::Extractor,
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    // Seed derived_records for Layer-3 semantic supersedes + contradicts synthesis
    sqlx::query(
        "INSERT INTO derived_records
            (id, kind, subject, attribute, claim_scope, memory_scope, polarity, text, status, version, created_at, updated_at)
         VALUES
            ('M-old', 'guidance', 'prompt_cache', 'prefix', 'global', 'general', 'positive', 'Old timestamp rule', 'superseded', 1, '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z'),
            ('M-new', 'guidance', 'prompt_cache', 'prefix', 'global', 'general', 'positive', 'Keep static prefix immutable', 'active', 2, '2026-12-18T00:00:00Z', '2026-12-18T00:00:00Z'),
            ('M-contra', 'guidance', 'prompt_cache', 'prefix', 'global', 'general', 'negative', 'Never freeze prefix', 'active', 1, '2026-12-17T00:00:00Z', '2026-12-17T00:00:00Z')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Create 3 snapshots touching both task:noisy_a and task:useful_b, but hits only on task:useful_b
    for idx in 0..3 {
        let ev = format!("ev:n{idx}");
        save_snapshot(
            &pool,
            &MapSnapshotRecord {
                event_key: ev.clone(),
                bot_id: "coder".into(),
                algo_version: ALGO_VERSION.into(),
                rendered_text: "## Map".into(),
                manifest: MapManifest {
                    algo_version: ALGO_VERSION.into(),
                    seed_ids: vec![],
                    node_ids: vec!["task:noisy_a".into(), "task:useful_b".into()],
                    edges: vec![],
                    scores: vec![],
                    suppressed_ids: vec![],
                    unexpanded_counts: vec![],
                },
                token_estimate: 10,
                build_us: 50,
                created_at: now.into(),
            },
        )
        .await
        .unwrap();

        record_telemetry(
            &pool,
            &TelemetryRecord {
                event_key: ev,
                bot_id: "coder".into(),
                signal_kind: TelemetrySignal::MapHit,
                node_id: Some("task:useful_b".into()),
                was_in_graph: Some(true),
                shortest_hops: Some(0),
                ppr_score: None,
                cut_reason: None,
            },
        )
        .await
        .unwrap();
    }

    let noise = analyze_anchor_noise(&pool, 3, 0.05).await.unwrap();
    let noisy_entry = noise
        .iter()
        .find(|r| r.anchor_id == "anchor:noisy")
        .unwrap();
    assert!(noisy_entry.recommended_non_transmissive);
    let useful_entry = noise
        .iter()
        .find(|r| r.anchor_id == "anchor:useful")
        .unwrap();
    assert!(!useful_entry.recommended_non_transmissive);

    let report = maintain_context_graph(&pool, 3, 0.05).await.unwrap();
    assert_eq!(report.anchors_flagged_noisy, 1);
    assert_eq!(report.supersedes_edges_added, 1);
    assert_eq!(report.contradicts_edges_added, 1);

    let noisy_flag: i64 =
        sqlx::query_scalar("SELECT non_transmissive FROM kg_nodes WHERE id = 'anchor:noisy'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(noisy_flag, 1);

    let useful_flag: i64 =
        sqlx::query_scalar("SELECT non_transmissive FROM kg_nodes WHERE id = 'anchor:useful'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(useful_flag, 0);

    let sup_edge: i64 = sqlx::query_scalar(
        "SELECT active FROM kg_edges WHERE src = 'mem:M-new' AND dst = 'mem:M-old' AND rel = 'supersedes'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sup_edge, 1);

    let contra_edge: i64 = sqlx::query_scalar(
        "SELECT active FROM kg_edges WHERE src = 'mem:M-new' AND dst = 'mem:M-contra' AND rel = 'contradicts'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(contra_edge, 1);

    // Second run is idempotent on semantic edges & anchor flags
    let report2 = maintain_context_graph(&pool, 3, 0.05).await.unwrap();
    assert_eq!(report2.anchors_flagged_noisy, 0);
    assert_eq!(report2.supersedes_edges_added, 0);
    assert_eq!(report2.contradicts_edges_added, 0);
}
