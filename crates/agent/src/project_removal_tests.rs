use std::sync::Arc;

use sqlx::SqlitePool;

use super::*;

async fn test_pool() -> Arc<SqlitePool> {
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

async fn project_with_folder(pool: &SqlitePool, dir: &std::path::Path) {
    sqlx::query("INSERT INTO projects (id,name,created_at,updated_at) VALUES ('p1','Demo','2026-10-17T00:00:00Z','2026-10-17T00:00:00Z')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_folders (id,project_id,path,name,created_at) VALUES ('f1','p1',?,'demo','2026-10-17T00:00:00Z')")
        .bind(dir.display().to_string())
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn removing_a_project_keeps_its_folders_on_disk() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "# demo").unwrap();
    project_with_folder(&pool, dir.path()).await;

    let removed = remove_project(&pool, "p1").await.unwrap();

    assert_eq!(removed.name, "Demo");
    assert_eq!(removed.kept_paths, vec![dir.path().display().to_string()]);
    assert!(dir.path().join("README.md").exists());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM projects")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn removing_a_project_folder_unlinks_it_and_keeps_the_directory() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    project_with_folder(&pool, dir.path()).await;

    let path = remove_project_folder(&pool, "p1", "f1").await.unwrap();

    assert_eq!(path, dir.path().display().to_string());
    assert!(dir.path().exists());
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_folders")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(matches!(
        remove_project_folder(&pool, "p1", "f1").await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn removing_an_unknown_project_is_not_found() {
    let pool = test_pool().await;
    assert!(matches!(
        remove_project(&pool, "missing").await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn deleted_active_task_does_not_block_project_removal() {
    let pool = test_pool().await;
    let dir = tempfile::tempdir().unwrap();
    project_with_folder(&pool, dir.path()).await;
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES('t1','owner','create-t1','digest',0,'Task','request','[]','p1','running','2026-10-16','2026-10-16')")
        .execute(pool.as_ref()).await.unwrap();
    assert!(matches!(
        remove_project(&pool, "p1").await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query("UPDATE tasks SET deleted_at='2026-10-17' WHERE task_id='t1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(remove_project(&pool, "p1").await.unwrap().name, "Demo");
}
