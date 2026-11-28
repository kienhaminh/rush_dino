//! Failure modes: a turn on a Build mission that does not recall its project, or a project
//! recorded for one mission leaking to another.
use super::*;

#[tokio::test]
async fn a_mission_recalls_the_project_the_server_recorded_for_it() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    sqlx::query(
        "INSERT INTO mission_folders (mission_id, folder) VALUES ('m1','/tmp/a'), ('m2','/tmp/b')",
    )
    .execute(&pool)
    .await
    .unwrap();
    set_project(&pool, "m1", Some("repo-1")).await.unwrap();

    let on_m1 = RecallScopes::for_turn(&pool, "scout", Some("m1")).await;
    assert_eq!(on_m1.keys(), ["general", "project:repo-1", "bot:scout"]);
    let on_m2 = RecallScopes::for_turn(&pool, "scout", Some("m2")).await;
    assert_eq!(on_m2.keys(), ["general", "bot:scout"]);
    let unpinned = RecallScopes::for_turn(&pool, "", Some("chat")).await;
    assert_eq!(unpinned.keys(), ["general"]);
}

/// Failure modes: an export that mixes scopes, or accepts a scope it cannot name.
#[tokio::test]
async fn export_lists_one_scope_and_rejects_unknown_ones() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    for (id, scope, text) in [
        ("g", "general", "General fact."),
        ("b", "bot:scout", "Scout fact."),
    ] {
        sqlx::query(
            "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
             VALUES (?1,'global','memory','s','a','global','positive',?2,'active','now','now',?3)",
        )
        .bind(id)
        .bind(text)
        .bind(scope)
        .execute(&pool)
        .await
        .unwrap();
    }
    crate::agent_task_memory::AgentTaskMemory::new(std::sync::Arc::new(pool.clone()))
        .save_bot_memory("scout", "Prefer RFCs.", "operator")
        .await
        .unwrap();

    let general = export_markdown(&pool, "general").await.unwrap();
    assert!(
        general.contains("General fact.") && !general.contains("Scout"),
        "{general}"
    );
    let scout = export_markdown(&pool, "bot:scout").await.unwrap();
    assert!(
        scout.contains("## Seat notes\n\nPrefer RFCs.") && scout.contains("Scout fact."),
        "{scout}"
    );
    for bad in ["global", "bot:../x", "project:", "bot:"] {
        assert!(export_markdown(&pool, bad).await.is_err(), "{bad}");
    }
}
