use super::{global_guidance_section, project_guidance_section};

#[tokio::test]
async fn project_prompt_only_receives_its_project_wide_active_guidance() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    for (id, claim_scope, target, status) in [
        ("own", "project:one", "project", "active"),
        ("agent", "project:one", "agent:writer", "active"),
        ("tool", "project:one", "tool:bash", "active"),
        ("skill", "project:one", "skill:review", "active"),
        ("main", "project:one", "main", "active"),
        ("other", "project:two", "project", "active"),
        ("retired", "project:one", "project", "retired"),
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, 'project:one', 'guidance', 's', 'a', ?2, 'positive', ?3, ?1, ?4, 'now', 'now')")
            .bind(id).bind(claim_scope).bind(target).bind(status).execute(&pool).await.unwrap();
    }
    let prompt = project_guidance_section(&pool, "one").await.unwrap();
    assert!(prompt.contains("- own"));
    for excluded in ["agent", "tool", "skill", "main", "other", "retired"] {
        assert!(
            !prompt.contains(&format!("- {excluded}")),
            "unexpected {excluded}: {prompt}"
        );
    }
}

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
async fn agent_guidance_is_scoped_and_frozen_in_the_epoch() {
    use crate::epoch::{EpochAgent, EpochSnapshot, EpochStore};
    use crate::system_prompt::PromptLayers;
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    for (id, scope, claim_scope, target, status) in [
        (
            "project-writer",
            "one",
            "project:one",
            "agent:writer",
            "active",
        ),
        (
            "other-writer",
            "two",
            "project:two",
            "agent:writer",
            "active",
        ),
        (
            "global-writer",
            "global",
            "global",
            "agent:writer",
            "active",
        ),
        (
            "project-reviewer",
            "one",
            "project:one",
            "agent:reviewer",
            "active",
        ),
        (
            "retired-writer",
            "one",
            "project:one",
            "agent:writer",
            "retired",
        ),
    ] {
        sqlx::query("INSERT INTO derived_records (id, scope, kind, subject, attribute, claim_scope, polarity, target, text, status, created_at, updated_at) VALUES (?1, ?2, 'guidance', 's', 'a', ?3, 'positive', ?4, ?1, ?5, 'now', 'now')")
            .bind(id).bind(scope).bind(claim_scope).bind(target).bind(status).execute(pool.as_ref()).await.unwrap();
    }
    let mut snapshot = EpochSnapshot {
        layers: PromptLayers {
            l1_static: String::new(),
            l2_slow: String::new(),
            l3_fast: String::new(),
            project_context: String::new(),
            guidance: String::new(),
            pinned_instructions: String::new(),
        },
        agents: ["writer", "reviewer"]
            .into_iter()
            .map(|name| EpochAgent {
                name: name.to_owned(),
                system_prompt: "base".to_owned(),
                tools: None,
            })
            .collect(),
        tool_digest: String::new(),
    };
    super::add_agent_guidance(pool.as_ref(), Some("one"), false, &mut snapshot)
        .await
        .unwrap();
    let store = EpochStore::new(pool.clone());
    let epoch = store.capture(snapshot).await.unwrap();
    sqlx::query("UPDATE derived_records SET status='retired' WHERE id='project-writer'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let epoch = store.epoch(&epoch.id).await.unwrap();
    let writer = epoch.require_agent_prompt("writer").unwrap();
    assert!(writer.contains("project-writer"));
    for excluded in [
        "other-writer",
        "global-writer",
        "project-reviewer",
        "retired-writer",
    ] {
        assert!(!writer.contains(excluded), "{writer}");
    }
    let reviewer = epoch.require_agent_prompt("reviewer").unwrap();
    assert!(reviewer.contains("project-reviewer"));
    assert!(!reviewer.contains("project-writer"));
}

#[tokio::test]
async fn pending_unsupported_guidance_cannot_be_approved_but_can_be_retired() {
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
    for id in ["skill", "agent", "tool", "team", "preferences"] {
        let error = super::approve(&pool, home.path(), id, None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not supported"), "{error}");
        let status: String = sqlx::query_scalar("SELECT status FROM dream_changes WHERE id=?1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, "proposed");
    }
    let journal = super::journal(&pool, &super::DreamScope::Global, 100)
        .await
        .unwrap();
    for id in ["skill", "agent", "tool", "team", "preferences", "old"] {
        let change = journal.iter().find(|change| change.id == id).unwrap();
        assert!(change.detail["deliveryWarning"].as_str().is_some(), "{id}");
    }
    super::approve(&pool, home.path(), "old", None)
        .await
        .unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM derived_records WHERE id='old'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "retired");
}

#[tokio::test]
async fn pending_merge_cannot_combine_different_guidance_targets() {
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
    let error = super::approve(&pool, home.path(), "merge", None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("same target"), "{error}");
    let status: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM derived_records WHERE id IN ('first','second') ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(status, ["active", "active"]);
}
