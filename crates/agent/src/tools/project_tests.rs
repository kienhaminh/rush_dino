use super::*;

#[test]
fn project_tool_offers_unlinking_that_keeps_files_on_disk() {
    let actions = PROJECT_ACTIONS;
    assert!(actions.contains(&"remove_folder"));
    assert!(actions.contains(&"remove"));
    assert!(DESCRIPTION
        .contains("remove unlinks a Project and remove_folder unlinks one of its folders"));
    assert!(DESCRIPTION.contains("their files stay on disk"));
}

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
