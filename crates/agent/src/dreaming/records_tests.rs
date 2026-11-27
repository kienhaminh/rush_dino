use super::global_guidance_section;

#[tokio::test]
async fn global_prompts_receive_only_their_target() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    for target in [
        "main",
        "team",
        "agent:writer",
        "tool:bash",
        "skill:review",
        "user_preferences",
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'global', 'guidance', 's', 'a', 'global', 'positive', ?1, ?1, 'active', 'now', 'now')")
            .bind(target).execute(&pool).await.unwrap();
    }
    let main = global_guidance_section(&pool, "main").await.unwrap();
    let team = global_guidance_section(&pool, "team").await.unwrap();
    assert!(main.contains("- main"));
    assert!(team.contains("- team"));
    for target in [
        "team",
        "agent:writer",
        "tool:bash",
        "skill:review",
        "user_preferences",
    ] {
        assert!(!main.contains(&format!("- {target}")));
    }
    for target in [
        "main",
        "agent:writer",
        "tool:bash",
        "skill:review",
        "user_preferences",
    ] {
        assert!(!team.contains(&format!("- {target}")));
    }
}

#[tokio::test]
async fn agent_guidance_reaches_only_its_agent_and_is_frozen_in_the_epoch() {
    use crate::epoch::{EpochAgent, EpochSnapshot, EpochStore};
    use crate::system_prompt::PromptLayers;
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    for (id, target, status) in [
        ("writer-active", "agent:writer", "active"),
        ("reviewer-active", "agent:reviewer", "active"),
        ("writer-retired", "agent:writer", "retired"),
        ("main-guidance", "main", "active"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'global', 'guidance', 's', 'a', 'global', 'positive', ?2, ?1, ?3, 'now', 'now')")
            .bind(id).bind(target).bind(status).execute(pool.as_ref()).await.unwrap();
    }
    let mut snapshot = EpochSnapshot {
        layers: PromptLayers {
            l1_static: String::new(),
            l2_slow: String::new(),
            l3_fast: String::new(),
            guidance: String::new(),
            pinned_instructions: String::new(),
        },
        agents: ["writer", "reviewer"]
            .into_iter()
            .map(|name| EpochAgent {
                name: name.to_owned(),
                system_prompt: "base".to_owned(),
                tools: None,
                rules: None,
                temperament: None,
                owns: None,
                anti_jobs: None,
                oversight: None,
                proof_requirements: None,
            })
            .collect(),
        tool_digest: String::new(),
    };
    super::add_agent_guidance(pool.as_ref(), false, &mut snapshot)
        .await
        .unwrap();
    let store = EpochStore::new(pool.clone());
    let epoch = store.capture(snapshot).await.unwrap();
    sqlx::query("UPDATE derived_records SET status='retired' WHERE id='writer-active'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let epoch = store.epoch(&epoch.id).await.unwrap();
    let writer = epoch.require_agent_prompt("writer").unwrap();
    assert!(
        writer.contains("writer-active"),
        "frozen at capture: {writer}"
    );
    for excluded in ["reviewer-active", "writer-retired", "main-guidance"] {
        assert!(!writer.contains(excluded), "{writer}");
    }
    let reviewer = epoch.require_agent_prompt("reviewer").unwrap();
    assert!(reviewer.contains("reviewer-active"));
    assert!(!reviewer.contains("writer-active"));
}

#[tokio::test]
async fn unsupported_guidance_targets_never_apply_but_can_be_retired() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for (id, target, status) in [
        ("skill", "skill:review", "proposed"),
        ("agent", "agent:writer", "proposed"),
        ("tool", "tool:bash", "proposed"),
        ("team", "team", "proposed"),
        ("preferences", "user_preferences", "proposed"),
        ("old", "skill:review", "active"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'global', 'guidance', 's', 'a', 'global', 'positive', ?2, 'text', ?3, 'now', 'now')").bind(id).bind(target).bind(status).execute(&pool).await.unwrap();
        let operation = if id == "old" { "retire" } else { "add" };
        sqlx::query("INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, status, created_at) VALUES (?1, 'dream', 'global', ?2, ?1, 'proposed', 'now')").bind(id).bind(operation).execute(&pool).await.unwrap();
    }
    let journal = super::journal(&pool, &super::DreamScope::Global, 100)
        .await
        .unwrap();
    // A live item on a target that is not delivered says so in the journal.
    let old = journal.iter().find(|change| change.id == "old").unwrap();
    assert!(old.detail["deliveryWarning"].as_str().is_some(), "{old:?}");
    for id in ["skill", "agent", "tool", "team", "preferences"] {
        let error = apply(&pool, id).await.unwrap_err();
        assert!(error.to_string().contains("not supported"), "{id}: {error}");
    }
    apply(&pool, "old").await.unwrap();
    let (change, record): (String, String) = sqlx::query_as(
        "SELECT c.status, r.status FROM dream_changes c JOIN derived_records r \
         ON r.id=c.record_id WHERE c.id='old'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((change.as_str(), record.as_str()), ("applied", "retired"));
}

#[tokio::test]
async fn a_merge_cannot_combine_different_guidance_targets() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for (id, target, status) in [
        ("output", "main", "proposed"),
        ("first", "main", "active"),
        ("second", "team", "active"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'global', 'guidance', 's', 'a', 'global', 'positive', ?2, 'text', ?3, 'now', 'now')").bind(id).bind(target).bind(status).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, inputs_json, status, created_at) VALUES ('merge', 'dream', 'global', 'merge', 'output', '[\"first\",\"second\"]', 'proposed', 'now')").execute(&pool).await.unwrap();
    let error = apply(&pool, "merge").await.unwrap_err();
    assert!(error.to_string().contains("same target"), "{error}");
    let status: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM derived_records WHERE id IN ('first','second') ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(status, ["active", "active"]);

    // A commit drops the conflicting change, and the record it wrote leaves `proposed`.
    let mut tx = pool.begin().await.unwrap();
    super::drop_change(&mut tx, "merge", &error.to_string())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let output: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id='output'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(output, "dropped");
}

/// Applies written change `id` as a dream's commit would, committing only when it applies.
async fn apply(pool: &sqlx::SqlitePool, id: &str) -> rushdino_common::Result<()> {
    let mut tx = pool.begin().await?;
    super::apply_auto(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

/// A store with one dream and active pin `pin` on "response language".
async fn with_pin() -> (tempfile::TempDir, sqlx::SqlitePool) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    for statement in [
        "INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'completed', 'now')",
        "INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('pin', 'reply vietnamese pls', 'reply vietnamese pls', 'response language', 'now', 'v0')",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    (home, pool)
}

/// Writes and applies `operation` on pin `pin` as change `id`, with `text`.
async fn apply_pin_change(pool: &sqlx::SqlitePool, id: &str, operation: &str, text: &str) {
    let version: String =
        sqlx::query_scalar("SELECT updated_at FROM pinned_instructions WHERE id='pin'")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, scope, operation, pin_id, inputs_json, text, detail_json, status, created_at) VALUES (?1, 'dream', 'global', ?2, 'pin', '[\"pin\"]', ?3, json_object('pinVersions', json_object('pin', ?4)), 'proposed', 'now')")
        .bind(id).bind(operation).bind(text).bind(version).execute(pool).await.unwrap();
    apply(pool, id).await.unwrap();
}

async fn pin_row(pool: &sqlx::SqlitePool) -> (String, String, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT text, original_text, removed_at, superseded_by FROM pinned_instructions WHERE id='pin'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_pin_rephrase_and_retire_keep_the_users_words_and_undo_restores_them() {
    let (_home, pool) = with_pin().await;
    apply_pin_change(&pool, "rephrase", "pin_rephrase", "Reply in Vietnamese.").await;
    let rephrased = pin_row(&pool).await;
    assert_eq!(
        (rephrased.0.as_str(), rephrased.1.as_str()),
        ("Reply in Vietnamese.", "reply vietnamese pls")
    );
    super::undo(&pool, "rephrase", "unclear").await.unwrap();
    assert_eq!(pin_row(&pool).await.0, "reply vietnamese pls");
    let again = super::undo(&pool, "rephrase", "unclear").await.unwrap_err();
    assert!(again.to_string().contains("undone"), "{again}");

    // A retire stops delivery but keeps the text readable.
    apply_pin_change(&pool, "retire", "pin_retire", "reply vietnamese pls").await;
    let retired = pin_row(&pool).await;
    assert!(retired.2.is_some(), "{retired:?}");
    assert_eq!(retired.0, "reply vietnamese pls");

    // Undo never restores a pin while another is active on its key.
    sqlx::query("INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('newer', 'Reply in English.', 'Reply in English.', 'response language', 'now', 'now')")
        .execute(&pool).await.unwrap();
    let clash = super::undo(&pool, "retire", "wrong").await.unwrap_err();
    assert!(clash.to_string().contains("active on"), "{clash}");
    assert!(pin_row(&pool).await.2.is_some(), "the retire stays");
}

#[tokio::test]
async fn undo_refuses_a_pin_superseded_since() {
    let (_home, pool) = with_pin().await;
    apply_pin_change(&pool, "rephrase", "pin_rephrase", "Reply in Vietnamese.").await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE pinned_instructions SET superseded_by='newer', updated_at='later' WHERE id='pin'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO pinned_instructions (id, text, original_text, attribute, created_at, updated_at) VALUES ('newer', 'Reply in English.', 'Reply in English.', 'response language', 'now', 'now')")
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let error = super::undo(&pool, "rephrase", "wrong").await.unwrap_err();
    assert!(error.to_string().contains("changed since"), "{error}");
    assert_eq!(pin_row(&pool).await.3.as_deref(), Some("newer"));
}

#[tokio::test]
async fn undo_refuses_a_record_that_moved_on_and_a_removal_blocks_its_twin() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for id in ["moved", "kept"] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, text, status, version, created_at, updated_at) VALUES (?1, 'global', 'memory', 'user', ?1, 'global', 'positive', 'The user has a dog.', 'active', 1, 'now', 'now')")
            .bind(id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, base_version, reason, status, created_at) VALUES (?1, 'dream', 'global', 'retire', ?1, 1, 'gone', 'proposed', 'now')")
            .bind(id).execute(&pool).await.unwrap();
        apply(&pool, id).await.unwrap();
    }
    sqlx::query("UPDATE derived_records SET version=version+1 WHERE id='moved'")
        .execute(&pool)
        .await
        .unwrap();
    let error = super::undo(&pool, "moved", "wrong").await.unwrap_err();
    assert!(error.to_string().contains("changed since"), "{error}");
    let changelog = super::changelog(&pool, &super::DreamScope::Global, 10)
        .await
        .unwrap();
    let undoable = |id: &str| changelog.iter().find(|c| c.id == id).unwrap().undoable;
    assert!(
        !undoable("moved"),
        "the changelog does not offer an undo that would fail"
    );
    assert!(undoable("kept"));

    // An undone retire blocks a delete of the same record, and the reverse.
    super::undo(&pool, "kept", "wrong").await.unwrap();
    let scope = super::DreamScope::Global;
    for operation in ["retire", "delete"] {
        let blocked = super::turned_down_edit(&pool, &scope, operation, &["kept".to_owned()])
            .await
            .unwrap();
        assert_eq!(
            blocked.map(|(id, _)| id).as_deref(),
            Some("kept"),
            "{operation}"
        );
    }
}

#[tokio::test]
/// The delete is written without its text, as an older change may be: the changelog still
/// shows the removed words.
async fn a_deleted_guidance_item_keeps_its_kind_attribute_and_text_in_the_changelog() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, scope, trigger, status, started_at) VALUES ('dream', 'global', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) VALUES ('brief', 'global', 'guidance', 'team', 'reply length', 'global', 'positive', 'main', 'When replying, be brief.', 'active', 1, 'now', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, scope, operation, record_id, base_version, reason, status, created_at) VALUES ('delete', 'dream', 'global', 'delete', 'brief', 1, 'withdrawn', 'proposed', 'now')").execute(&pool).await.unwrap();
    apply(&pool, "delete").await.unwrap();
    let changelog = super::changelog(&pool, &super::DreamScope::Global, 10)
        .await
        .unwrap();
    let deleted = changelog
        .iter()
        .find(|change| change.id == "delete")
        .unwrap();
    assert_eq!(
        (
            deleted.kind.as_str(),
            deleted.attribute.as_deref(),
            deleted.action.as_str(),
            deleted.text.as_deref()
        ),
        (
            "guidance",
            Some("reply length"),
            "deleted",
            Some("When replying, be brief.")
        )
    );
    let stored: Option<String> =
        sqlx::query_scalar("SELECT text FROM dream_changes WHERE id='delete'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        stored.as_deref(),
        Some("When replying, be brief."),
        "kept on the change"
    );
}
