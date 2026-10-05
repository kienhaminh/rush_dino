use super::*;

const EXPECTED_BASELINE_VERSION: i64 = 20261005151800;

#[tokio::test]
async fn fresh_database_migrates_and_reopens_with_supported_task_states() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path).await.expect("open fresh db");
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('works', 'workflow_attempts', 'conversations')",
    )
    .fetch_all(&pool)
    .await
    .expect("list tables");
    assert_eq!(tables.len(), 3);
    let applied_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("list applied migrations");
    assert_eq!(applied_versions.len(), 20);
    assert_eq!(applied_versions.first(), Some(&EXPECTED_BASELINE_VERSION));
    assert_eq!(applied_versions.last(), Some(&20261005151819));

    sqlx::query(
        "INSERT INTO command_tasks (id, owner_id, project_id, conversation_id, run_id, admitted_by, \
           objective, mode, state, max_admissions, deadline_at, catalog_version, catalog_hash, created_at, updated_at) \
         VALUES ('task_1', 'owner', 'project', 'conversation', 'run_1', 'operator', 'work', 'reasoning', \
           'queued', 4, '2030-01-01T00:00:00Z', 1, 'hash', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .expect("insert a queued task");
    for state in [
        "queued",
        "running",
        "awaiting_agent",
        "verifying",
        "cancel_requested",
        "succeeded",
        "failed",
        "cancelled",
        "expired",
        "unknown",
    ] {
        sqlx::query("UPDATE command_tasks SET state = ? WHERE id = 'task_1'")
            .bind(state)
            .execute(&pool)
            .await
            .unwrap_or_else(|error| panic!("{state} refused: {error}"));
    }
    assert!(sqlx::query(
        "UPDATE command_tasks SET state = 'awaiting_approval' WHERE id = 'task_1'"
    )
    .execute(&pool)
    .await
    .is_err());
    let state: String = sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = 'task_1'")
        .fetch_one(&pool)
        .await
        .expect("task state after rejected transition");
    assert_eq!(state, "unknown");
    pool.close().await;

    let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
    reopened.close().await;
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "a current database is never reset"
    );
}

#[tokio::test]
async fn untracked_legacy_database_is_backed_up_and_rebuilt() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    {
        let legacy = init_pool(&db_path).await.expect("legacy pool");
        sqlx::raw_sql(
            "CREATE TABLE legacy_notes (id TEXT PRIMARY KEY, body TEXT NOT NULL); \
             INSERT INTO legacy_notes VALUES ('note_1', 'preserve me');",
        )
        .execute(&legacy)
        .await
        .expect("seed untracked legacy schema");
        legacy.close().await;
    }

    let pool = open_and_migrate(&db_path)
        .await
        .expect("rebuild untracked legacy db");
    let legacy_table_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'legacy_notes')",
    )
    .fetch_one(&pool)
    .await
    .expect("check rebuilt schema");
    assert!(!legacy_table_exists);
    pool.close().await;

    let backup = only_prebaseline_backup(home.path());
    let saved = SqlitePool::connect(&format!("sqlite://{}", backup.display()))
        .await
        .expect("open backup");
    let body: String = sqlx::query_scalar("SELECT body FROM legacy_notes WHERE id = 'note_1'")
        .fetch_one(&saved)
        .await
        .expect("legacy row kept in backup");
    assert_eq!(body, "preserve me");
}

#[tokio::test]
async fn database_before_the_baseline_is_backed_up_and_rebuilt() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let lock_path = home.path().join("data.db.workflow-dispatcher.lock");
    std::fs::write(&lock_path, "").expect("lock file");
    {
        let legacy = init_pool(&db_path).await.expect("legacy pool");
        sqlx::raw_sql(
            "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY); \
             INSERT INTO _sqlx_migrations VALUES (20261005143544), (20261005143723); \
             CREATE TABLE conversations (id TEXT PRIMARY KEY, title TEXT); \
             INSERT INTO conversations VALUES ('main', 'Main');",
        )
        .execute(&legacy)
        .await
        .expect("seed older tracked schema");
        legacy.close().await;
    }

    let pool = open_and_migrate(&db_path).await.expect("rebuild old db");
    let conversations: Vec<String> = sqlx::query_scalar("SELECT id FROM conversations")
        .fetch_all(&pool)
        .await
        .expect("list conversations");
    assert_eq!(conversations, ["desktop"]);
    pool.close().await;
    assert!(
        lock_path.exists(),
        "dispatcher lock files are never removed"
    );

    let backup = only_prebaseline_backup(home.path());
    let saved = SqlitePool::connect(&format!("sqlite://{}", backup.display()))
        .await
        .expect("open backup");
    let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(&saved)
        .await
        .expect("count legacy versions");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'main'")
        .fetch_one(&saved)
        .await
        .expect("legacy row");
    assert_eq!((versions, title.as_str()), (2, "Main"));
}

#[tokio::test]
async fn unknown_newer_migration_fails_without_resetting_or_backing_up() {
    const FUTURE_VERSION: i64 = 99_999_999_999_999;
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path)
        .await
        .expect("create current database");
    sqlx::query(
        "INSERT INTO conversations (id, title, source, created_at, updated_at) \
         VALUES ('preserve', 'Keep this row', 'desktop', 'created', 'updated')",
    )
    .execute(&pool)
    .await
    .expect("seed durable data");
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) \
         VALUES (?, 'future schema', CURRENT_TIMESTAMP, 1, X'00', 0)",
    )
    .bind(FUTURE_VERSION)
    .execute(&pool)
    .await
    .expect("record a future migration version");
    pool.close().await;

    let error = open_and_migrate(&db_path)
        .await
        .expect_err("future migration versions must fail validation");
    assert!(
        error.to_string().to_lowercase().contains("migration"),
        "{error}"
    );

    let preserved = SqlitePool::connect(&format!("sqlite://{}", db_path.display()))
        .await
        .expect("reopen without migration runner");
    let title: String = sqlx::query_scalar("SELECT title FROM conversations WHERE id = 'preserve'")
        .fetch_one(&preserved)
        .await
        .expect("original row remains");
    assert_eq!(title, "Keep this row");
    let version_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version = ?)")
            .bind(FUTURE_VERSION)
            .fetch_one(&preserved)
            .await
            .expect("future version remains");
    assert!(version_exists);
    preserved.close().await;
    assert!(
        prebaseline_backups(home.path()).is_empty(),
        "future schemas are never reset"
    );
}

fn prebaseline_backups(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .expect("read database directory")
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().contains(".pre-baseline-"))
        .collect()
}

fn only_prebaseline_backup(directory: &Path) -> PathBuf {
    let backups = prebaseline_backups(directory);
    assert_eq!(backups.len(), 1, "expected exactly one pre-baseline backup");
    backups.into_iter().next().expect("backup exists")
}
