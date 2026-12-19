use std::collections::BTreeSet;

use rushdino_common::test_db::memory_pool;

use crate::{
    backfill::backfill_all,
    extractor::{AnchorExtractor, DictionaryTerms},
    store::{
        delete_node_in, recompute_degrees, sync_agent_message_in, sync_bot_in, sync_bot_task_in,
        sync_derived_record_in, sync_document_review_in, sync_group_message_in,
        sync_handoff_revision_in, sync_observation_in, sync_task_evidence_in, sync_task_note_in,
        sync_task_wait_in, AgentMessageGraphRecord, BotGraphRecord, DerivedRecordGraphRecord,
        DocumentReviewGraphRecord, GroupMessageGraphRecord, HandoffGraphRecord,
        ObservationGraphRecord, TaskGraphRecord, TaskNoteGraphRecord, TaskWaitGraphRecord,
    },
    types::{
        anchor_file_id, anchor_pr_id, anchor_subject_id, anchor_sym_id, mem_node_id, msg_node_id,
        obs_node_id, review_node_id, task_node_id, ScopeKind,
    },
};

struct ExtractionSample {
    text: &'static str,
    excluded_quotes: &'static [&'static str],
    expected_ids: &'static [&'static str],
    forbidden_ids: &'static [&'static str],
}

#[test]
fn tier1_anchor_extraction_precision_recall_and_canonicalization() {
    let extractor = AnchorExtractor::new(
        Some("kienhaminh/rush_dino".to_owned()),
        DictionaryTerms {
            subjects: vec![
                "prompt-cache".to_owned(),
                "auth-middleware".to_owned(),
                "turn-context".to_owned(),
            ],
            areas: vec!["team-board".to_owned()],
            missions: vec!["mission-cache".to_owned()],
            bot_slugs: vec![],
        },
    );

    let samples = [
        ExtractionSample {
            text: "Xem lại ./crates/agent/src/engine/bootstrap.rs:151 và `TurnContext::prepare` trong PR #42 cho prompt-cache.",
            excluded_quotes: &[],
            expected_ids: &[
                "anchor:file:crates/agent/src/engine/bootstrap.rs",
                "anchor:sym:TurnContext::prepare",
                "anchor:pr:kienhaminh/rush_dino#42",
                "anchor:subject:prompt-cache",
            ],
            forbidden_ids: &[],
        },
        ExtractionSample {
            text: "Merged https://github.com/kienhaminh/rush_dino/pull/42#discussion_r9 touching crates/agent/src/engine/bootstrap.rs#L10-L20.",
            excluded_quotes: &[],
            expected_ids: &[
                "anchor:pr:kienhaminh/rush_dino#42",
                "anchor:file:crates/agent/src/engine/bootstrap.rs",
            ],
            forbidden_ids: &[],
        },
        ExtractionSample {
            text: "Fix team-board regression in `BotTaskStore` and `kg_map_snapshots` under mission-cache.",
            excluded_quotes: &[],
            expected_ids: &[
                "anchor:area:team-board",
                "anchor:sym:BotTaskStore",
                "anchor:sym:kg_map_snapshots",
                "anchor:subject:mission-cache",
            ],
            forbidden_ids: &[],
        },
        // Near-miss trap: version, date, HTTP protocol, generic backticks, stdlib stack trace, third-party quote
        ExtractionSample {
            text: "Release v1.2.3 on 2026/12/18 over http/1.1 returned `None` with `id` and `String`.\n\
                   at /rustc/abc123/library/core/src/panicking.rs:144\n\
                   Quoted from user: \"check crates/agent/src/fake_quote.rs\"",
            excluded_quotes: &["check crates/agent/src/fake_quote.rs"],
            expected_ids: &[],
            forbidden_ids: &[
                "anchor:file:v1.2.3",
                "anchor:file:2026/12/18",
                "anchor:file:http/1.1",
                "anchor:sym:None",
                "anchor:sym:id",
                "anchor:sym:String",
                "anchor:file:/rustc/abc123/library/core/src/panicking.rs",
                "anchor:file:crates/agent/src/fake_quote.rs",
            ],
        },
    ];

    let mut tp = 0usize;
    let mut fp = 0usize;
    let mut fn_count = 0usize;

    for sample in &samples {
        let excluded: Vec<String> = sample
            .excluded_quotes
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let got: BTreeSet<String> = extractor
            .extract(sample.text, &excluded)
            .into_iter()
            .map(|a| a.id)
            .collect();
        let expected: BTreeSet<String> = sample
            .expected_ids
            .iter()
            .map(|s| (*s).to_owned())
            .collect();

        for id in &got {
            if expected.contains(id) {
                tp += 1;
            } else {
                fp += 1;
            }
        }
        for id in &expected {
            if !got.contains(id) {
                fn_count += 1;
            }
        }
        for trap in sample.forbidden_ids {
            assert!(
                !got.contains(*trap),
                "near-miss trap leaked into extraction: {trap}, got={got:?}"
            );
        }
    }

    let precision = tp as f64 / ((tp + fp).max(1) as f64);
    let recall = tp as f64 / ((tp + fn_count).max(1) as f64);
    println!(
        "[Tier 1 Extraction] precision={precision:.3} recall={recall:.3} tp={tp} fp={fp} fn={fn_count}"
    );
    assert!(
        precision >= 0.95,
        "Tier 1 Precision={precision:.3} < 0.95 (tp={tp}, fp={fp})"
    );
    assert!(
        recall >= 0.85,
        "Tier 1 Recall={recall:.3} < 0.85 (tp={tp}, fn={fn_count})"
    );

    // Explicit canonicalization equivalence check
    let a1 = extractor.extract("./crates/agent/src/engine/bootstrap.rs:151", &[]);
    let a2 = extractor.extract("crates/agent/src/engine/bootstrap.rs#L10-L20", &[]);
    assert_eq!(a1, a2);
    assert_eq!(
        a1[0].id,
        anchor_file_id("crates/agent/src/engine/bootstrap.rs")
    );

    let p1 = extractor.extract("PR #42", &[]);
    let p2 = extractor.extract(
        "https://github.com/kienhaminh/rush_dino/pull/42#discussion_r9",
        &[],
    );
    assert_eq!(p1[0].id, p2[0].id);
    assert_eq!(p1[0].id, anchor_pr_id("kienhaminh/rush_dino#42"));
    assert_eq!(
        anchor_sym_id("TurnContext::prepare"),
        "anchor:sym:TurnContext::prepare"
    );
    assert_eq!(
        anchor_subject_id("prompt-cache"),
        "anchor:subject:prompt-cache"
    );
}

#[tokio::test]
async fn tier1_causal_lineage_lifecycle_and_backfill_invariants() {
    let pool = memory_pool().await.expect("memory pool");
    let extractor = AnchorExtractor::default();
    let now = "2026-12-18T02:00:00Z";

    // Seed real operational rows + sync graph in transaction
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();

    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1 LIMIT 1")
        .fetch_optional(&mut *tx)
        .await
        .unwrap()
        .unwrap_or_else(|| "00000000-0000-4000-8000-000000000001".to_owned());
    let coder_id = "00000000-0000-4000-8000-000000000002";
    let reviewer_id = "00000000-0000-4000-8000-000000000003";

    sqlx::query(
        "INSERT OR IGNORE INTO bots (id, slug, display_name, description, system_prompt, is_main, created_at, updated_at)
         VALUES (?2, 'main', 'Main', 'Lead', 'sys', 1, ?1, ?1),
                (?3, 'coder', 'Coder', 'Rust engineer', 'sys', 0, ?1, ?1),
                (?4, 'reviewer', 'Reviewer', 'Code reviewer', 'sys', 0, ?1, ?1)",
    )
    .bind(now)
    .bind(&main_id)
    .bind(coder_id)
    .bind(reviewer_id)
    .execute(&mut *tx)
    .await
    .unwrap();

    for (id, slug, desc, mgr) in [
        (main_id.as_str(), "main", "Lead", None),
        (coder_id, "coder", "Rust engineer", Some(main_id.as_str())),
        (
            reviewer_id,
            "reviewer",
            "Code reviewer",
            Some(main_id.as_str()),
        ),
    ] {
        sync_bot_in(
            &mut tx,
            &BotGraphRecord {
                id: id.to_owned(),
                slug: slug.to_owned(),
                display_name: slug.to_owned(),
                description: desc.to_owned(),
                reports_to: mgr.map(str::to_owned),
                updated_at: now.to_owned(),
            },
        )
        .await
        .unwrap();
    }

    sqlx::query(
        "INSERT INTO bot_tasks (id, title, description, status, priority, assigned_agent, created_by, created_at, updated_at)
         VALUES ('T-11', 'Split prefix_ephemeral', 'In crates/agent/src/engine/bootstrap.rs', 'in_progress', 'high', 'reviewer', 'main', ?1, ?1),
                ('T-14', 'Stabilize TurnContext cache', 'Depends on T-11', 'in_progress', 'high', 'coder', 'main', ?1, ?1),
                ('T-15', 'Subtask tests', 'Add test', 'todo', 'medium', 'coder', 'coder', ?1, ?1)",
    )
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE bot_tasks SET parent_id = 'T-14' WHERE id = 'T-15'")
        .execute(&mut *tx)
        .await
        .unwrap();

    sync_bot_task_in(
        &mut tx,
        &TaskGraphRecord {
            id: "T-11".into(),
            title: "Split prefix_ephemeral".into(),
            description: "In crates/agent/src/engine/bootstrap.rs".into(),
            status: "in_progress".into(),
            assigned_agent: Some("reviewer".into()),
            parent_id: None,
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: None,
            areas: vec!["agent".into()],
            labels: vec![],
            mission_id: Some("m1".into()),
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
            description: "Fix `TurnContext::prepare`".into(),
            status: "in_progress".into(),
            assigned_agent: Some("coder".into()),
            parent_id: None,
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: Some("m81".into()),
            areas: vec!["agent".into()],
            labels: vec![],
            mission_id: Some("m1".into()),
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
            id: "T-15".into(),
            title: "Subtask tests".into(),
            description: "Add test".into(),
            status: "todo".into(),
            assigned_agent: Some("coder".into()),
            parent_id: Some("T-14".into()),
            origin_group_id: None,
            origin_channel_id: None,
            last_message_id: None,
            areas: vec![],
            labels: vec![],
            mission_id: Some("m1".into()),
            created_at: now.into(),
            updated_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    // Wait on dependency + review -> changes_requested -> approved -> resumed
    sync_task_wait_in(
        &mut tx,
        &TaskWaitGraphRecord {
            task_id: "T-14".into(),
            owner: "coder".into(),
            waiting_for: "reviewer".into(),
            dependency_id: Some("T-11".into()),
            review_id: Some("R-3".into()),
            reason: "Need prefix split and review".into(),
            state: "waiting".into(),
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    sync_document_review_in(
        &mut tx,
        &DocumentReviewGraphRecord {
            id: "R-3".into(),
            space_id: "space-1".into(),
            path: "crates/agent/src/engine/bootstrap.rs".into(),
            task_id: "T-14".into(),
            reviewer: "reviewer".into(),
            status: "changes_requested".into(),
            comment: Some("Split prefix_ephemeral".into()),
            event_at: now.into(),
        },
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

    sync_task_note_in(
        &mut tx,
        &TaskNoteGraphRecord {
            id: "N-1".into(),
            task_id: "T-14".into(),
            author: "system".into(),
            body: "Waiting for reviewer".into(),
            kind: "system_event".into(),
            reply_to_note_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_agent_message_in(
        &mut tx,
        &AgentMessageGraphRecord {
            id: "m81".into(),
            from_agent: "main".into(),
            to_agent: "coder".into(),
            content: "Please fix cache miss in crates/agent/src/engine/bootstrap.rs".into(),
            kind: "request".into(),
            reply_to_message_id: None,
            mission_id: Some("m1".into()),
            artifact_refs: vec!["crates/agent/src/engine/bootstrap.rs".into()],
            root_chat_conversation_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_group_message_in(
        &mut tx,
        &GroupMessageGraphRecord {
            id: "g12".into(),
            group_id: "grp-1".into(),
            author: "main".into(),
            body: "Track bootstrap.rs cache".into(),
            parent_id: None,
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_handoff_revision_in(
        &mut tx,
        &HandoffGraphRecord {
            revision_id: "h1".into(),
            parent_revision: None,
            recipient: "coder".into(),
            author: "main".into(),
            scope_kind: "team".into(),
            scope_id: "".into(),
            content: "Initial handoff".into(),
            created_at: now.into(),
        },
    )
    .await
    .unwrap();
    sync_handoff_revision_in(
        &mut tx,
        &HandoffGraphRecord {
            revision_id: "h2".into(),
            parent_revision: Some("h1".into()),
            recipient: "coder".into(),
            author: "main".into(),
            scope_kind: "team".into(),
            scope_id: "".into(),
            content: "Updated handoff".into(),
            created_at: now.into(),
        },
    )
    .await
    .unwrap();

    sync_observation_in(
        &mut tx,
        &ObservationGraphRecord {
            id: "O-19".into(),
            provenance: "user".into(),
            kind: "correction".into(),
            content: "Do not put timestamps in static prompt".into(),
            agent_id: Some("coder".into()),
            message_id: Some("m81".into()),
            third_party_quotes: vec![],
            created_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    sync_derived_record_in(
        &mut tx,
        &DerivedRecordGraphRecord {
            id: "M-08".into(),
            kind: "guidance".into(),
            subject: "prompt-cache".into(),
            memory_scope: "general".into(),
            tier: "long_term".into(),
            text: "Keep static system prompt byte-identical".into(),
            status: "active".into(),
            evidence: vec!["O-19".into()],
            team_delivery_eligible: true,
            supersedes_id: Some("M-03".into()),
            created_at: now.into(),
            updated_at: now.into(),
        },
        &extractor,
    )
    .await
    .unwrap();

    tx.commit().await.unwrap();

    // Verify causal edges exist and are active
    for (src, dst, rel) in [
        (task_node_id("T-14"), msg_node_id("m81"), "spawned_by"),
        (task_node_id("T-14"), task_node_id("T-11"), "blocked_by"),
        (task_node_id("T-14"), review_node_id("R-3"), "waiting_on"),
        (review_node_id("R-3"), task_node_id("T-14"), "caused_rework"),
        (obs_node_id("O-19"), msg_node_id("m81"), "corrected"),
        (mem_node_id("M-08"), obs_node_id("O-19"), "distilled_from"),
        (mem_node_id("M-08"), mem_node_id("M-03"), "supersedes"),
    ] {
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT active FROM kg_edges WHERE src = ?1 AND dst = ?2 AND rel = ?3",
        )
        .bind(&src)
        .bind(&dst)
        .bind(rel)
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert_eq!(
            active,
            Some(1),
            "missing causal edge {src} -[{rel}]-> {dst}"
        );
    }

    // Approve review + resume wait: verify deactivation transitions
    let mut tx2 = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sync_document_review_in(
        &mut tx2,
        &DocumentReviewGraphRecord {
            id: "R-3".into(),
            space_id: "space-1".into(),
            path: "crates/agent/src/engine/bootstrap.rs".into(),
            task_id: "T-14".into(),
            reviewer: "reviewer".into(),
            status: "approved".into(),
            comment: Some("Looks good".into()),
            event_at: now.into(),
        },
    )
    .await
    .unwrap();
    sync_task_wait_in(
        &mut tx2,
        &TaskWaitGraphRecord {
            task_id: "T-14".into(),
            owner: "coder".into(),
            waiting_for: "reviewer".into(),
            dependency_id: Some("T-11".into()),
            review_id: Some("R-3".into()),
            reason: "Need prefix split and review".into(),
            state: "resumed".into(),
            created_at: now.into(),
        },
    )
    .await
    .unwrap();
    tx2.commit().await.unwrap();

    let rework_active: i64 = sqlx::query_scalar(
        "SELECT active FROM kg_edges WHERE src = 'review:R-3' AND dst = 'task:T-14' AND rel = 'caused_rework'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rework_active, 0);

    let blocked_active: i64 = sqlx::query_scalar(
        "SELECT active FROM kg_edges WHERE src = 'task:T-14' AND dst = 'task:T-11' AND rel = 'blocked_by'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(blocked_active, 0);

    assert_degree_parity(&pool).await;

    // Delete node T-15 and check degree consistency
    let mut tx3 = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    delete_node_in(&mut tx3, "task:T-15").await.unwrap();
    tx3.commit().await.unwrap();

    assert_degree_parity(&pool).await;

    let first = backfill_all(&pool).await.unwrap();
    let counts = graph_counts(&pool).await;
    assert_eq!(first, backfill_all(&pool).await.unwrap());
    assert_eq!(counts, graph_counts(&pool).await);
}

async fn assert_degree_parity(pool: &sqlx::SqlitePool) {
    let degrees = || {
        sqlx::query_as::<_, (String, i64)>("SELECT id, degree FROM kg_nodes ORDER BY id")
            .fetch_all(pool)
    };
    let before = degrees().await.unwrap();
    recompute_degrees(pool).await.unwrap();
    assert_eq!(before, degrees().await.unwrap());
}

async fn graph_counts(pool: &sqlx::SqlitePool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM kg_nodes), (SELECT COUNT(*) FROM kg_edges WHERE active = 1)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn degree_counts_active_edges_once_per_endpoint() {
    let pool = memory_pool().await.unwrap();
    sqlx::query("INSERT INTO kg_nodes (id, kind, layer, summary, scope_kind, event_at, updated_at)
        VALUES ('a','task','operational','','global','t','t'), ('b','task','operational','','global','t','t')")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO kg_edges (src, dst, rel, edge_class, weight, provenance, active, created_at)
        VALUES ('a','b','first','causal',1,'runtime',1,'t'),
               ('a','b','second','causal',1,'runtime',1,'t'),
               ('a','a','loop','causal',1,'runtime',1,'t'),
               ('b','a','retired','causal',1,'runtime',0,'t')",
    )
    .execute(&pool)
    .await
    .unwrap();
    recompute_degrees(&pool).await.unwrap();
    let degrees: Vec<i64> =
        sqlx::query_scalar("SELECT degree FROM kg_nodes WHERE id IN ('a','b') ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(degrees, [3, 2]);
}
