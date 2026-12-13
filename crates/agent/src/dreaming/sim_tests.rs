use std::sync::Arc;

use super::{
    has_stale_model, list, mark_bot_model_changed, recent_failed_diff, record_in,
    resolve_stale_for_record_in, stale_record_ids, NewSimEntry,
};
use crate::{
    agent_manager::{AgentManager, AgentTemplate},
    dreaming::skill_proposals::invariants_preserved,
};

async fn seed_dream_and_record(
    pool: &sqlx::SqlitePool,
    record_id: &str,
    target: &str,
    change_id: &str,
) {
    sqlx::query(
        "INSERT OR IGNORE INTO dream_runs (id, trigger, status, started_at) \
         VALUES ('dream-1', 'manual', 'completed', '2026-12-03T00:00:00Z')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, \
         polarity, target, issue, text, status, version, created_at, updated_at) \
         VALUES (?1, 'guidance', 'team', ?1, 'global', 'general', 'positive', ?2, 'issue-1', \
         'When replying, cite files.', 'active', 1, '2026-12-03T00:00:00Z', '2026-12-03T00:00:00Z')",
    )
    .bind(record_id)
    .bind(target)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO dream_changes (id, dream_id, operation, record_id, base_version, status, created_at) \
         VALUES (?1, 'dream-1', 'add', ?2, 0, 'applied', '2026-12-03T00:00:00Z')",
    )
    .bind(change_id)
    .bind(record_id)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn model_change_marks_bot_sim_entries_stale_and_resolves_on_reverify() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    seed_dream_and_record(
        &pool,
        "rec-w",
        "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "chg-w",
    )
    .await;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    record_in(
        &mut tx,
        &NewSimEntry {
            dream_id: Some("dream-1"),
            change_id: Some("chg-w"),
            proposal_id: None,
            record_id: Some("rec-w"),
            issue_key: "cite files",
            target_scope: "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            target_model: "model-v1",
            edit_diff: "add: When replying, cite files.",
            rationale: "operator asked for file paths",
            predicted_effect: "apply add for agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            status: "applied",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(!has_stale_model(&pool).await.unwrap());
    let marked = mark_bot_model_changed(&pool, "dddddddd-dddd-4ddd-8ddd-dddddddddddd", "model-v2")
        .await
        .unwrap();
    assert_eq!(marked, 1);
    assert!(has_stale_model(&pool).await.unwrap());
    assert!(stale_record_ids(&pool).await.unwrap().contains("rec-w"));

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    resolve_stale_for_record_in(&mut tx, "rec-w", "model-v2", true, "passed under model-v2")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(!has_stale_model(&pool).await.unwrap());
    let entries = list(
        &pool,
        Some("agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd"),
        10,
    )
    .await
    .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].status, "applied");
    assert_eq!(entries[0].target_model, "model-v2");
    assert_eq!(
        entries[0].observed_effect.as_deref(),
        Some("passed under model-v2")
    );
}

#[tokio::test]
async fn save_bot_model_change_marks_sim_stale_without_affecting_other_bots() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    seed_dream_and_record(
        &pool,
        "rec-w",
        "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        "chg-w",
    )
    .await;
    seed_dream_and_record(&pool, "rec-r", "agent:reviewer", "chg-r").await;

    let manager = AgentManager::with_pool(pool.clone(), home.path().join("agents"));
    let mut writer = AgentTemplate {
        id: "dddddddd-dddd-4ddd-8ddd-dddddddddddd".to_owned(),
        slug: "writer".to_owned(),
        is_main: false,
        display_name: Some("Writer".to_owned()),
        description: "Writes drafts".to_owned(),
        system_prompt: "Write clearly.".to_owned(),
        rules: None,
        icon: None,
        tools: None,
        skills: None,
        color: None,
        avatar: None,
        profile_id: None,
        model: Some("model-v1".to_owned()),
        model_tier: None,
        effort: None,
        inbox_enabled: true,
        claim_tags: None,
        temperament: None,
    };
    manager.save_bot_inner(&writer, false, true).await.unwrap();

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for (chg, rec, scope) in [
        (
            "chg-w",
            "rec-w",
            "agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd",
        ),
        ("chg-r", "rec-r", "agent:reviewer"),
    ] {
        record_in(
            &mut tx,
            &NewSimEntry {
                dream_id: Some("dream-1"),
                change_id: Some(chg),
                proposal_id: None,
                record_id: Some(rec),
                issue_key: "issue-1",
                target_scope: scope,
                target_model: "model-v1",
                edit_diff: "add: When replying, cite files.",
                rationale: "",
                predicted_effect: "",
                status: "applied",
            },
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    writer.model = Some("model-v2".to_owned());
    manager.save_bot(&writer).await.unwrap();

    let writer_entries = list(
        &pool,
        Some("agent:dddddddd-dddd-4ddd-8ddd-dddddddddddd"),
        10,
    )
    .await
    .unwrap();
    let reviewer_entries = list(&pool, Some("agent:reviewer"), 10).await.unwrap();
    assert_eq!(writer_entries[0].status, "stale_model");
    assert_eq!(reviewer_entries[0].status, "applied");
}

#[tokio::test]
async fn rejected_and_reverted_diffs_are_tracked_by_sim() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    seed_dream_and_record(&pool, "rec-1", "main", "chg-1").await;

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    record_in(
        &mut tx,
        &NewSimEntry {
            dream_id: Some("dream-1"),
            change_id: Some("chg-1"),
            proposal_id: None,
            record_id: Some("rec-1"),
            issue_key: "reply length",
            target_scope: "main",
            target_model: "model-v1",
            edit_diff: "add: When replying, stay under 3 lines.",
            rationale: "user asked for brevity",
            predicted_effect: "apply add for main",
            status: "reverted",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    assert!(recent_failed_diff(
        &pool,
        "Reply Length",
        "main",
        "add: when replying, stay under 3 lines"
    )
    .await
    .unwrap());
    assert!(!recent_failed_diff(
        &pool,
        "Reply Length",
        "main",
        "add: When replying to status checks, use bullets."
    )
    .await
    .unwrap());
}

#[test]
fn invariants_preserved_guards_sop_invariants_verbatim() {
    let base = "---\nname: release-sop\ndescription: Ship safely.\n---\n\n## Invariants\n- Never force-push main.\n- Never skip tests.\n\n## Playbook\n1. Run clippy.\n";
    let valid_delta = "---\nname: release-sop\ndescription: Ship safely.\n---\n\n## Invariants\n- Never force-push main.\n- Never skip tests.\n\n## Playbook\n1. Run clippy.\n2. Tag the release.\n";
    let tampered = "---\nname: release-sop\ndescription: Ship safely.\n---\n\n## Invariants\n- Never force-push main.\n\n## Playbook\n1. Run clippy.\n";
    let removed =
        "---\nname: release-sop\ndescription: Ship safely.\n---\n\n## Playbook\n1. Run clippy.\n";

    assert!(invariants_preserved(base, valid_delta));
    assert!(!invariants_preserved(base, tampered));
    assert!(!invariants_preserved(base, removed));
    assert!(invariants_preserved(
        "## Playbook\n1. Step",
        "## Playbook\n1. Step\n2. Next"
    ));
}
