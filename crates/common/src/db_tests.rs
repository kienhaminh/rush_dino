use super::*;

const EXPECTED_BASELINE_VERSION: i64 = 20261129000000;

#[tokio::test]
async fn cancelled_custom_begin_does_not_swallow_later_writes() {
    use sqlx::Connection;
    use std::{
        future::Future,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
    };

    struct Ready(tokio::sync::Notify);
    impl Wake for Ready {
        fn wake(self: Arc<Self>) {
            self.0.notify_one();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.notify_one();
        }
    }
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("data.db");
    let pool = init_pool(&path).await.unwrap();
    let observer = init_pool(&path).await.unwrap();
    let mut connection = pool.acquire().await.unwrap();
    // Force the later write to use this connection or its replacement.
    let mut held = Vec::new();
    for _ in 1..pool.options().get_max_connections() {
        held.push(pool.acquire().await.unwrap());
    }
    sqlx::query("CREATE TABLE cancellation_probe (status TEXT NOT NULL)")
        .execute(&mut *connection)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cancellation_probe VALUES ('running')")
        .execute(&mut *connection)
        .await
        .unwrap();
    let blocker = observer.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let ready = Arc::new(Ready(tokio::sync::Notify::new()));
    let waker = Waker::from(ready.clone());
    let mut cx = Context::from_waker(&waker);
    let mut begin = Box::pin(connection.begin_with("BEGIN IMMEDIATE"));
    // Acknowledge BEGIN, then cancel while custom-statement validation awaits its handle.
    assert!(matches!(begin.as_mut().poll(&mut cx), Poll::Pending));
    blocker.rollback().await.unwrap();
    ready.0.notified().await;
    assert!(matches!(begin.as_mut().poll(&mut cx), Poll::Pending));
    drop(begin);
    drop(connection);

    let mut later = pool.acquire().await.unwrap();
    sqlx::query("UPDATE cancellation_probe SET status = 'stopped'")
        .execute(&mut *later)
        .await
        .unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM cancellation_probe")
        .fetch_one(&observer)
        .await
        .unwrap();
    assert_eq!(
        status, "stopped",
        "a later write must be committed outside the cancelled transaction"
    );
}

#[tokio::test]
async fn fresh_database_migrates_and_reopens() {
    let home = tempfile::tempdir().expect("temp dir");
    let db_path = home.path().join("data.db");
    let pool = open_and_migrate(&db_path).await.expect("open fresh db");
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('runtime_runs', 'conversations')",
    )
    .fetch_all(&pool)
    .await
    .expect("list tables");
    assert_eq!(tables.len(), 2);
    let peer_tables: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('peer_devices', 'peer_messages')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(peer_tables, 0);
    let obsolete: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN \
         ('command_approvals', 'sandbox_audit_log', 'library_pins', \
         'learning_reviews', 'learning_issue_occurrences', 'learning_lessons', 'idx_global_learning_issue_key', \
         'main_questions', 'idx_main_questions_scope', 'idx_main_questions_escalated', \
         'output_seen', 'telegram_bot_state', 'telegram_runtime_status', 'telegram_chat_bindings', \
         'telegram_updates', 'telegram_outbox', 'telegram_group_bindings', 'telegram_pairing_sessions', \
         'telegram_paired_users', 'telegram_connection_events', 'variants', 'experiment_variants', \
         'trial_verdicts', 'trial_judgements', 'variant_promotions')",
    )
    .fetch_one(&pool)
    .await
    .expect("obsolete objects");
    assert_eq!(obsolete, 0);
    let applied_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .expect("list applied migrations");
    assert_eq!(applied_versions, [EXPECTED_BASELINE_VERSION]);
    let seeded: (String, String) = sqlx::query_as(
        "SELECT (SELECT display_name FROM bots WHERE id = 'main'), \
                (SELECT title FROM conversations WHERE id = 'desktop')",
    )
    .fetch_one(&pool)
    .await
    .expect("baseline seed rows");
    assert_eq!(seeded, ("Dino".to_owned(), "Desktop".to_owned()));

    pool.close().await;

    let reopened = open_and_migrate(&db_path).await.expect("reopen current db");
    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&reopened)
        .await
        .expect("integrity check");
    assert_eq!(integrity, "ok");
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
    {
        let legacy = init_pool(&db_path).await.expect("legacy pool");
        sqlx::raw_sql(
            "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY); \
             INSERT INTO _sqlx_migrations VALUES (20261005151800), (20261128140000); \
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

// A deferred transaction that reads, then writes after another connection
// committed, fails at once with "database is locked": busy_timeout does not
// cover a lock upgrade. BEGIN IMMEDIATE makes the other writer wait instead.
#[tokio::test]
async fn read_then_write_transactions_hold_the_write_lock_from_the_start() {
    let home = tempfile::tempdir().expect("temporary home");
    let pool = init_pool(&home.path().join("data.db")).await.unwrap();
    sqlx::query("CREATE TABLE counter (n INTEGER)")
        .execute(&pool)
        .await
        .unwrap();
    let count = "SELECT COUNT(*) FROM counter";
    let insert = "INSERT INTO counter (n) VALUES (1)";

    let mut deferred = pool.begin().await.unwrap();
    let _: i64 = sqlx::query_scalar(count)
        .fetch_one(&mut *deferred)
        .await
        .unwrap();
    sqlx::query(insert).execute(&pool).await.unwrap();
    let upgrade = sqlx::query(insert).execute(&mut *deferred).await;
    assert!(
        upgrade
            .as_ref()
            .is_err_and(|error| error.to_string().contains("database is locked")),
        "{upgrade:?}"
    );
    deferred.rollback().await.unwrap();

    let mut immediate = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let _: i64 = sqlx::query_scalar(count)
        .fetch_one(&mut *immediate)
        .await
        .unwrap();
    let other = tokio::spawn({
        let pool = pool.clone();
        async move { sqlx::query(insert).execute(&pool).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    sqlx::query(insert).execute(&mut *immediate).await.unwrap();
    immediate.commit().await.unwrap();
    other.await.unwrap().unwrap();
    let rows: i64 = sqlx::query_scalar(count).fetch_one(&pool).await.unwrap();
    assert_eq!(rows, 3);
}
