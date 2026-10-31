use super::*;

#[tokio::test]
async fn listed_projects_carry_their_folders_for_remove_folder() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query("INSERT INTO projects (id,name,created_at,updated_at) VALUES ('p1','Demo','2026-10-17T00:00:00Z','2026-10-17T00:00:00Z')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_folders (id,project_id,path,name,created_at) VALUES ('f1','p1','/tmp/demo','demo','2026-10-17T00:00:00Z')")
        .execute(&pool)
        .await
        .unwrap();

    let listed = project_summaries(&pool, Some("demo")).await.unwrap();

    assert_eq!(listed[0]["id"], "p1");
    assert_eq!(listed[0]["folders"][0]["id"], "f1");
    assert_eq!(listed[0]["folders"][0]["path"], "/tmp/demo");
}

#[tokio::test]
async fn a_created_project_can_be_renamed() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();

    let created = create_project(&pool, "eval-sandbox", "").await.unwrap();
    let id = created["projectId"].as_str().unwrap();
    assert!(id.starts_with("proj_"), "{created}");
    let renamed = update_project(&pool, id, Some("eval-sandbox-2"), None)
        .await
        .unwrap();

    assert_eq!(renamed["name"], "eval-sandbox-2");
    let listed = project_summaries(&pool, Some("eval-sandbox-2"))
        .await
        .unwrap();
    assert_eq!(listed[0]["id"], id);
    assert!(update_project(&pool, "proj_missing", Some("x"), None)
        .await
        .is_err());
}
