use rushdino_common::db::{open_dev, open_path, open_pool, run_migrations};
use sqlx::Row;

#[tokio::test]
async fn open_pool_and_migrations_create_core_schema_idempotently() {
    let pool = open_pool("sqlite::memory:").await.unwrap();
    run_migrations(&pool).await.unwrap();
    run_migrations(&pool).await.unwrap();

    let rows = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let names: Vec<String> = rows.into_iter().map(|r| r.get("name")).collect();

    for expected in [
        "_sqlx_migrations",
        "bots",
        "dream_runs",
        "idempotency_keys",
        "memories",
        "memories_fts",
        "messages",
        "plugins",
        "routine_runs",
        "routines",
        "sandbox_checkpoints",
        "sandbox_grants",
        "sandbox_pending",
        "sessions",
        "tasks",
        "trace_spans",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "expected table '{expected}' in {names:?}"
        );
    }

    let has_session_id: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('memories') WHERE name IN ('session_id', 'source_seq')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(has_session_id, 2);

    let has_session_cols: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name IN ('bot_id', 'status')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(has_session_cols, 2);

    let has_msg_bot_id: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'bot_id'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(has_msg_bot_id, 1);

    let fk_enabled: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(fk_enabled, 1);
}

#[tokio::test]
async fn open_path_creates_parent_dirs_enables_wal_and_persists_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("nested").join("sessions.db");

    {
        let pool = open_path(&db_path).await.unwrap();
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");

        sqlx::query(
            "INSERT INTO bots (id, name, instructions, updated_at) VALUES ('main', 'Dino', '', '2027-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
    }

    let reopened = open_path(&db_path).await.unwrap();
    let name: String = sqlx::query_scalar("SELECT name FROM bots WHERE id = 'main'")
        .fetch_one(&reopened)
        .await
        .unwrap();
    assert_eq!(name, "Dino");
}

#[tokio::test]
async fn open_dev_recreates_database_on_migration_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("sessions.db");

    {
        let pool = open_path(&db_path).await.unwrap();
        sqlx::query(
            "INSERT INTO bots (id, name, instructions, updated_at) VALUES ('old', 'Legacy', '', '2027-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        // Corrupt the recorded migration checksum to simulate an edited migration conflict.
        sqlx::query("UPDATE _sqlx_migrations SET checksum = X'DEADBEEF'")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    // Production open_path must refuse the conflicting migration.
    assert!(open_path(&db_path).await.is_err());

    // Dev open_dev must wipe db + WAL sidecars, re-migrate cleanly, and drop stale rows.
    let pool = open_dev(&db_path).await.unwrap();
    let legacy_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bots WHERE id = 'old'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(legacy_count, 0);

    // Subsequent normal open_path succeeds on the freshly migrated database.
    pool.close().await;
    let reopened = open_path(&db_path).await.unwrap();
    let migration_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
        .fetch_one(&reopened)
        .await
        .unwrap();
    assert_eq!(migration_count, 3);
}
