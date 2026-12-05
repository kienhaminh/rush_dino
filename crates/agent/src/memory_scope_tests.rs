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
