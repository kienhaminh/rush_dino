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
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'guidance', 's', 'a', 'global', 'positive', ?1, ?1, 'active', 'now', 'now')")
            .bind(target).execute(&pool).await.unwrap();
    }
    let main = global_guidance_section(&pool, "main").await.unwrap();
    let team = global_guidance_section(&pool, "team").await.unwrap();
    assert!(main.contains("- main"));
    assert!(
        team.is_empty(),
        "unsupported legacy team guidance stays private"
    );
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
async fn work_prompts_include_only_eligible_team_rules_and_deduplicate() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO observations (id, source_id, provenance, kind, content, evidence_json, created_at) VALUES ('obs', 'source', 'user', 'correction', 'rule', '{\"userMessageId\":\"private-message\"}', 'now')")
        .execute(&pool).await.unwrap();
    for (id, target, scope, status, eligible, text, evidence) in [
        (
            "a",
            "team",
            "global",
            "active",
            1,
            "When writing, cite sources.",
            "[\"obs\"]",
        ),
        (
            "b",
            "main",
            "global",
            "active",
            0,
            "when writing, cite sources",
            "[]",
        ),
        (
            "c",
            "agent:writer",
            "global",
            "active",
            0,
            "Writer only",
            "[]",
        ),
        (
            "legacy",
            "team",
            "global",
            "active",
            0,
            "Legacy",
            "[\"obs\"]",
        ),
        (
            "scoped",
            "team",
            "target:project",
            "active",
            1,
            "Scoped",
            "[\"obs\"]",
        ),
        (
            "missing",
            "team",
            "global",
            "active",
            1,
            "Missing",
            "[\"absent\"]",
        ),
        (
            "retired",
            "team",
            "global",
            "retired",
            1,
            "Retired",
            "[\"obs\"]",
        ),
        (
            "candidate",
            "team",
            "global",
            "waiting",
            0,
            "Candidate",
            "[\"obs\"]",
        ),
        (
            "old-waiting",
            "team",
            "global",
            "waiting",
            0,
            "Old waiting",
            "[\"obs\"]",
        ),
    ] {
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, target, text, evidence_json, status, team_delivery_eligible, created_at, updated_at) VALUES (?1, 'guidance', 'team', ?1, ?2, 'general', 'positive', ?3, ?4, ?5, ?6, ?7, 'now', 'now')")
            .bind(id).bind(scope).bind(target).bind(text).bind(evidence).bind(status).bind(eligible).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, detail_json, status, created_at) VALUES ('candidate-add', 'dream', 'add', 'candidate', '{\"teamCandidate\":true}', 'waiting', 'now')")
        .execute(&pool).await.unwrap();
    let current = super::current(&pool).await.unwrap();
    assert!(current.iter().any(|record| record.id == "candidate"));
    assert!(!current
        .iter()
        .any(|record| record.id == "old-waiting" || record.id == "legacy"));
    let main = super::prompt_guidance_section(&pool, "main", true)
        .await
        .unwrap();
    assert!(main.starts_with("## Team guidance\n"), "{main}");
    assert_eq!(main.matches("cite sources").count(), 1, "{main}");
    let peer = super::prompt_guidance_section(&pool, "writer", true)
        .await
        .unwrap();
    assert!(
        peer.contains("cite sources") && peer.contains("Writer only"),
        "{peer}"
    );
    let channel = super::prompt_guidance_section(&pool, "writer", false)
        .await
        .unwrap();
    assert!(!channel.contains("## Learned guidance"), "{channel}");
    assert!(channel.contains("cite sources"), "{channel}");
    for excluded in ["Writer only", "Legacy", "Scoped", "Missing", "Retired"] {
        assert!(!channel.contains(excluded), "{channel}");
    }
    sqlx::query("INSERT INTO claim_attributes (name, description, created_at) VALUES ('test-private', '', 'now')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO pinned_instructions (id, text, original_text, attribute, scope_owner, operator_message_id, created_at, updated_at) VALUES ('pin', 'private', 'private', 'test-private', 'main', 'private-message', 'now', 'now')")
        .execute(&pool).await.unwrap();
    assert!(!super::prompt_guidance_section(&pool, "writer", true)
        .await
        .unwrap()
        .contains("cite sources"));
}

#[tokio::test]
async fn agent_guidance_reaches_only_its_agent() {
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
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'guidance', 's', 'a', 'global', 'positive', ?2, ?1, ?3, 'now', 'now')")
            .bind(id).bind(target).bind(status).execute(pool.as_ref()).await.unwrap();
    }
    let writer = super::agent_guidance_section(pool.as_ref(), "writer", false)
        .await
        .unwrap();
    assert!(writer.contains("writer-active"), "{writer}");
    for excluded in ["reviewer-active", "writer-retired", "main-guidance"] {
        assert!(!writer.contains(excluded), "{writer}");
    }
    let reviewer = super::agent_guidance_section(pool.as_ref(), "reviewer", false)
        .await
        .unwrap();
    assert!(reviewer.contains("reviewer-active"));
    assert!(!reviewer.contains("writer-active"));
}

#[tokio::test]
async fn unsupported_guidance_targets_never_apply_but_can_be_retired() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for (id, target, status) in [
        ("skill", "skill:review", "proposed"),
        ("agent", "agent:writer", "proposed"),
        ("tool", "tool:bash", "proposed"),
        ("team", "team", "proposed"),
        ("preferences", "user_preferences", "proposed"),
        ("old", "skill:review", "active"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'guidance', 's', 'a', 'global', 'positive', ?2, 'text', ?3, 'now', 'now')").bind(id).bind(target).bind(status).execute(&pool).await.unwrap();
        let operation = if id == "old" { "retire" } else { "add" };
        sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, status, created_at) VALUES (?1, 'dream', ?2, ?1, 'proposed', 'now')").bind(id).bind(operation).execute(&pool).await.unwrap();
    }
    let journal = super::journal(&pool, 100).await.unwrap();
    // A live item on a target that is not delivered says so in the journal.
    let old = journal.iter().find(|change| change.id == "old").unwrap();
    assert!(old.detail["deliveryWarning"].as_str().is_some(), "{old:?}");
    let agent = journal.iter().find(|change| change.id == "agent").unwrap();
    assert!(agent.detail["deliveryWarning"].is_null(), "{agent:?}");
    for id in ["skill", "tool", "team", "preferences"] {
        let error = apply(&pool, id).await.unwrap_err();
        assert!(error.to_string().contains("not supported"), "{id}: {error}");
    }
    apply(&pool, "agent").await.unwrap();
    let (agent_change, agent_record): (String, String) = sqlx::query_as(
        "SELECT c.status, r.status FROM dream_changes c JOIN derived_records r \
         ON r.id=c.record_id WHERE c.id='agent'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (agent_change.as_str(), agent_record.as_str()),
        ("applied", "active")
    );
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
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for (id, target, status) in [
        ("output", "main", "proposed"),
        ("first", "main", "active"),
        ("second", "team", "active"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'guidance', 's', 'a', 'global', 'positive', ?2, 'text', ?3, 'now', 'now')").bind(id).bind(target).bind(status).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, inputs_json, status, created_at) VALUES ('merge', 'dream', 'merge', 'output', '[\"first\",\"second\"]', 'proposed', 'now')").execute(&pool).await.unwrap();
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
        "INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')",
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
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, pin_id, inputs_json, text, detail_json, status, created_at) VALUES (?1, 'dream', ?2, 'pin', '[\"pin\"]', ?3, json_object('pinVersions', json_object('pin', ?4)), 'proposed', 'now')")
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
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    for id in ["moved", "kept"] {
        sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, text, status, version, created_at, updated_at) VALUES (?1, 'memory', 'user', ?1, 'global', 'positive', 'The user has a dog.', 'active', 1, 'now', 'now')")
            .bind(id).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, base_version, reason, status, created_at) VALUES (?1, 'dream', 'retire', ?1, 1, 'gone', 'proposed', 'now')")
            .bind(id).execute(&pool).await.unwrap();
        apply(&pool, id).await.unwrap();
    }
    sqlx::query("UPDATE derived_records SET version=version+1 WHERE id='moved'")
        .execute(&pool)
        .await
        .unwrap();
    let error = super::undo(&pool, "moved", "wrong").await.unwrap_err();
    assert!(error.to_string().contains("changed since"), "{error}");
    let changelog = super::changelog(&pool, 10).await.unwrap();
    let undoable = |id: &str| changelog.iter().find(|c| c.id == id).unwrap().undoable;
    assert!(
        !undoable("moved"),
        "the changelog does not offer an undo that would fail"
    );
    assert!(undoable("kept"));

    // An undone retire blocks a delete of the same record, and the reverse.
    super::undo(&pool, "kept", "wrong").await.unwrap();
    for operation in ["retire", "delete"] {
        let blocked = super::turned_down_edit(&pool, operation, &["kept".to_owned()])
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
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) VALUES ('brief', 'guidance', 'team', 'reply length', 'global', 'positive', 'main', 'When replying, be brief.', 'active', 1, 'now', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, base_version, reason, status, created_at) VALUES ('delete', 'dream', 'delete', 'brief', 1, 'withdrawn', 'proposed', 'now')").execute(&pool).await.unwrap();
    apply(&pool, "delete").await.unwrap();
    let changelog = super::changelog(&pool, 10).await.unwrap();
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

#[tokio::test]
async fn stale_regressions_detects_active_guidance_tested_under_other_model() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_runs (id, trigger, status, started_at) VALUES ('dream', 'manual', 'completed', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) VALUES ('g1', 'guidance', 'team', 'style', 'global', 'positive', 'main', 'When replying, be brief.', 'active', 1, 'now', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) VALUES ('g-retired', 'guidance', 'team', 'old', 'global', 'positive', 'main', 'Old retired rule.', 'retired', 1, 'now', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, status, created_at) VALUES ('c1', 'dream', 'add', 'g1', 'applied', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, status, created_at) VALUES ('c2', 'dream', 'add', 'g-retired', 'applied', 'now')").execute(&pool).await.unwrap();

    let provider =
        rushdino_providers::Provider::OpenRouter(rushdino_providers::CompletionsProvider::new(
            "http://127.0.0.1:9".into(),
            "noop".into(),
            None,
            Some("openrouter".into()),
        ));
    let choice = crate::background_model::BackgroundChoice {
        provider: std::sync::Arc::new(provider),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "model-new".into(),
    };
    let judge = crate::dreaming::judge::DreamJudge::new(None, None, &choice.provider, "model-new");
    let routes = crate::dreaming::routing::DreamRoutes::single_for_test("main", &choice, judge);

    // No cases yet -> not stale.
    assert!(!super::stale_regressions(&pool, &routes).await.unwrap());

    // Retired item with old model case -> ignored.
    sqlx::query("INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, passed, created_at) VALUES ('rc-ret', 'g-retired', 'c2', 'ep', 1, 'model-old', 1, '2026-01-01T00:00:00Z')").execute(&pool).await.unwrap();
    assert!(!super::stale_regressions(&pool, &routes).await.unwrap());

    // Active item tested under old model -> stale.
    sqlx::query("INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, passed, created_at) VALUES ('rc1', 'g1', 'c1', 'ep1', 1, 'model-old', 1, '2026-01-01T00:00:00Z')").execute(&pool).await.unwrap();
    assert!(super::stale_regressions(&pool, &routes).await.unwrap());

    // Newer case under current model supersedes older case -> no longer stale.
    sqlx::query("INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, passed, created_at) VALUES ('rc2', 'g1', 'c1', 'ep2', 1, 'model-new', 1, '2026-01-02T00:00:00Z')").execute(&pool).await.unwrap();
    assert!(!super::stale_regressions(&pool, &routes).await.unwrap());

    // A peer is current under its own model even when Main uses a different model.
    sqlx::query("INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, polarity, target, text, status, version, created_at, updated_at) VALUES ('g-peer', 'guidance', 'peer', 'style', 'global', 'positive', 'agent:writer', 'When writing, be brief.', 'active', 1, 'now', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes (id, dream_id, operation, record_id, status, created_at) VALUES ('c-peer', 'dream', 'add', 'g-peer', 'applied', 'now')").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_regression_cases (id, record_id, change_id, episode, applies, model, passed, created_at, bot_id) VALUES ('rc-peer', 'g-peer', 'c-peer', 'ep', 1, 'peer-model', 1, '2026-01-02T00:00:00Z', 'writer')").execute(&pool).await.unwrap();
    let peer_choice = crate::background_model::BackgroundChoice {
        provider: choice.provider.clone(),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "peer-model".into(),
    };
    let main_judge =
        crate::dreaming::judge::DreamJudge::new(None, None, &choice.provider, &choice.model);
    let peer_judge = crate::dreaming::judge::DreamJudge::new(
        None,
        None,
        &peer_choice.provider,
        &peer_choice.model,
    );
    let routes = crate::dreaming::routing::DreamRoutes::for_test([
        ("main", &choice, main_judge),
        ("writer", &peer_choice, peer_judge),
    ]);
    assert!(!super::stale_regressions(&pool, &routes).await.unwrap());
    // A legacy case is stale even if the historical and current model names match.
    sqlx::query("UPDATE dream_regression_cases SET bot_id='' WHERE id='rc-peer'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(super::stale_regressions(&pool, &routes).await.unwrap());
    sqlx::query("UPDATE dream_regression_cases SET bot_id='writer' WHERE id='rc-peer'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!super::stale_regressions(&pool, &routes).await.unwrap());
    sqlx::query("UPDATE dream_regression_cases SET model='old-peer' WHERE id='rc-peer'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(super::stale_regressions(&pool, &routes).await.unwrap());
}

#[tokio::test]
async fn legacy_peer_regression_cases_remain_unknown_until_retested() {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "CREATE TABLE derived_records (id TEXT PRIMARY KEY, target TEXT);
         CREATE TABLE dream_regression_cases (record_id TEXT, episode TEXT, model TEXT);
         INSERT INTO derived_records VALUES ('main', 'main'), ('peer', 'agent:writer'), ('team', 'team');
         INSERT INTO dream_regression_cases VALUES
           ('main', 'main episode', 'old'), ('peer', 'private episode', 'old'), ('team', 'team episode', 'old');",
    ).execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../common/migrations/20261211010000_dream_regression_bot.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT record_id, episode, model, bot_id FROM dream_regression_cases ORDER BY record_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "main".into(),
                "main episode".into(),
                "old".into(),
                "main".into()
            ),
            (
                "peer".into(),
                "private episode".into(),
                "old".into(),
                "".into()
            ),
            (
                "team".into(),
                "team episode".into(),
                "old".into(),
                "".into()
            ),
        ]
    );
}
