use std::{path::Path, time::Duration};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
    ConnectOptions, SqlitePool,
};

use crate::error::Result;

/// Initialises a SQLite connection pool with performance-tuned pragma settings.
///
/// All pragmas are set via `SqliteConnectOptions` so they are applied at
/// connection-open time (one syscall) rather than as separate async queries
/// after the pool is created. This removes at least 2 extra round-trips from
/// the startup critical path.
///
/// Pragma choices:
/// - `journal_mode = WAL`           — concurrent readers + single writer; durable on crash
/// - `synchronous  = NORMAL`        — safe with WAL; skips `fsync` on every write (default=FULL)
/// - `foreign_keys = ON`            — enforce FK constraints
/// - `busy_timeout = 5000`          — wait up to 5 s instead of failing on lock contention
/// - `cache_size   = -8000`         — 8 MB page cache per connection (negative = KB)
/// - `mmap_size    = 134217728`     — up to 128 MB memory-mapped reads; faster sequential scans
/// - `temp_store   = MEMORY`        — hold temp tables in RAM instead of on disk
pub async fn init_pool(db_path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = db_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .disable_statement_logging()
        // Performance-tuned pragmas applied at connection open time
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
        .pragma("cache_size", "-2000") // 2 MB page cache per connection (was 8 MB)
        .pragma("mmap_size", "33554432") // 32 MB memory-mapped I/O (was 128 MB)
        .pragma("temp_store", "memory"); // temp tables stay in RAM

    let pool = SqlitePoolOptions::new()
        .min_connections(1) // keep one connection warm; avoids cold-open on first query
        .max_connections(8) // 8 connections balances RAM and concurrency (was 16)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> Result<()> {
    // Keep this wrapper close to the migration directory so new SQL files
    // are picked up by rebuilds in test-only crates as well.
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    #[tokio::test]
    async fn migration_002_applies_cleanly() {
        let pool = SqlitePool::connect(":memory:").await.expect("in-memory db");
        run_migrations(&pool)
            .await
            .expect("migrations should apply");

        // Verify new columns exist by inserting a row that uses them.
        sqlx::query(
            "INSERT INTO conversations (id, title, created_at, updated_at) \
             VALUES ('c1', 'test', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .expect("insert conversation");

        sqlx::query(
            "INSERT INTO runtime_runs \
             (id, kind, state, title, provider, model, \
              policy_decision, approval_state, sandbox_state, effective_scope, \
              abort_requested, created_at, updated_at, trace_id) \
             VALUES ('r1', 'assistant', 'queued', 'test', 'anthropic', 'claude-sonnet-4-6', \
                     'allow', 'not_required', 'unknown', 'workspace', \
                     0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'trace-uuid-here')",
        )
        .execute(&pool)
        .await
        .expect("runtime_runs should accept trace_id column");

        // Verify tool_logs accepts duration_ms and success columns.
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, created_at) \
             VALUES ('m1', 'c1', 'user', 'hello', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .expect("insert message");

        sqlx::query(
            "INSERT INTO tool_logs \
             (id, message_id, tool_name, arguments, result, is_error, created_at, duration_ms, success) \
             VALUES ('t1', 'm1', 'bash', '{}', 'ok', 0, '2026-01-01T00:00:00Z', 42, 1)",
        )
        .execute(&pool)
        .await
        .expect("tool_logs should accept duration_ms and success columns");

        // Verify usage_metrics accepts ttft_ms and total_ms columns.
        sqlx::query(
            "INSERT INTO usage_metrics \
             (id, conversation_id, provider, model, auth_method, \
              prompt_tokens, completion_tokens, total_tokens, created_at, ttft_ms, total_ms) \
             VALUES ('u1', 'c1', 'anthropic', 'claude-sonnet-4-6', 'apikey', \
                     100, 50, 150, '2026-01-01T00:00:00Z', 312, 1850)",
        )
        .execute(&pool)
        .await
        .expect("usage_metrics should accept ttft_ms and total_ms columns");
    }

    #[tokio::test]
    async fn migration_021_keeps_main_legacy_and_scopes_existing_gateway_sessions() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory db");
        let mut before = sqlx::migrate!("./migrations");
        before.migrations = std::borrow::Cow::Owned(
            before
                .migrations
                .iter()
                .filter(|m| m.version < 20)
                .cloned()
                .collect(),
        );
        before.run(&pool).await.expect("migrations up to 019");

        let ts = "2026-01-01T00:00:00Z";
        for (id, kind) in [
            ("main", "user"),
            ("old-chat", "user"),
            ("tg-42", "user"),
            ("sub-agent", "agent"),
        ] {
            sqlx::query(
                "INSERT INTO conversations (id, title, kind, created_at, updated_at) \
                 VALUES (?1, ?1, ?2, ?3, ?3)",
            )
            .bind(id)
            .bind(kind)
            .bind(ts)
            .execute(&pool)
            .await
            .expect("seed conversation");
            sqlx::query(
                "INSERT INTO messages (id, conversation_id, role, content, created_at) \
                 VALUES (?1, ?2, 'user', 'hi', ?3)",
            )
            .bind(format!("m-{id}"))
            .bind(id)
            .bind(ts)
            .execute(&pool)
            .await
            .expect("seed message");
        }
        sqlx::query(
            "INSERT INTO gateway_sessions (id, channel_id, sender_id, conversation_id, last_active) \
             VALUES ('gs1', 'telegram', '42', 'main::telegram', ?1)",
        )
        .bind(ts)
        .execute(&pool)
        .await
        .expect("seed gateway session");

        run_migrations(&pool).await.expect("apply 020");

        let ids: Vec<(String, String)> =
            sqlx::query_as("SELECT id, kind FROM conversations ORDER BY id")
                .fetch_all(&pool)
                .await
                .expect("list conversations");
        for expected in [
            ("desktop", "user"),
            ("main", "user"),
            ("sub-agent", "agent"),
        ] {
            assert!(ids.contains(&(expected.0.to_owned(), expected.1.to_owned())));
        }
        assert!(
            !ids.iter().any(|(id, _)| id == "mobile"),
            "the empty seeded mobile conversation is retired"
        );
        assert_eq!(
            ids.len(),
            4,
            "one empty conversation is created per old session"
        );
        let orphan_messages: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM messages WHERE conversation_id IN ('old-chat', 'tg-42')",
        )
        .fetch_one(&pool)
        .await
        .expect("count messages");
        assert_eq!(orphan_messages, 0);
        let legacy_source: String =
            sqlx::query_scalar("SELECT source FROM conversations WHERE id = 'main'")
                .fetch_one(&pool)
                .await
                .expect("legacy main source");
        assert_eq!(legacy_source, "legacy");
        let legacy_message_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = 'main'")
                .fetch_one(&pool)
                .await
                .expect("count preserved main history");
        assert_eq!(legacy_message_count, 1);
        let gateway_conversation: String =
            sqlx::query_scalar("SELECT conversation_id FROM gateway_sessions WHERE id = 'gs1'")
                .fetch_one(&pool)
                .await
                .expect("gateway session");
        assert_ne!(gateway_conversation, "main");
        let gateway_source: String =
            sqlx::query_scalar("SELECT source FROM conversations WHERE id = ?1")
                .bind(gateway_conversation)
                .fetch_one(&pool)
                .await
                .expect("gateway conversation source");
        assert_eq!(gateway_source, "telegram");
    }

    #[tokio::test]
    async fn migration_026_keeps_mobile_conversation_with_history() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory db");
        let mut before = sqlx::migrate!("./migrations");
        before.migrations = std::borrow::Cow::Owned(
            before
                .migrations
                .iter()
                .filter(|m| m.version < 26)
                .cloned()
                .collect(),
        );
        before.run(&pool).await.expect("migrations up to 025");
        sqlx::query(
            "INSERT INTO messages (id, conversation_id, role, content, created_at) \
             VALUES ('m1', 'mobile', 'user', 'hi', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .expect("seed mobile message");

        run_migrations(&pool).await.expect("apply 026");

        let kept: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE id = 'mobile'")
                .fetch_one(&pool)
                .await
                .expect("count mobile conversation");
        assert_eq!(kept, 1, "mobile history stays readable");
    }

    async fn legacy_kanban_pool(statuses: &[(&str, &str)]) -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory db");
        sqlx::raw_sql(
            "CREATE TABLE kanban_tasks (id TEXT PRIMARY KEY, status TEXT NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);\
             CREATE TABLE agent_match_outcomes (id TEXT PRIMARY KEY);\
             CREATE TABLE agent_health_events (id TEXT PRIMARY KEY);",
        )
        .execute(&pool)
        .await
        .expect("legacy Kanban tables");
        for (id, status) in statuses {
            sqlx::query("INSERT INTO kanban_tasks (id,status,title,description,created_at,updated_at) VALUES (?,?,?,?,'now','now')")
                .bind(id)
                .bind(status)
                .bind(id)
                .bind("legacy task")
                .execute(&pool)
                .await
                .expect("legacy task row");
        }
        pool
    }

    #[tokio::test]
    async fn kanban_retirement_archives_backlog_and_preserves_status() {
        let pool = legacy_kanban_pool(&[("queued", "backlog"), ("done", "done")]).await;
        sqlx::raw_sql(include_str!("../migrations/023_retire_kanban.sql"))
            .execute(&pool)
            .await
            .expect("retirement migration");

        let archived: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id,status,archive_reason,archived_at FROM archived_kanban_tasks ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .expect("archived rows");
        assert_eq!(archived.len(), 2);
        assert_eq!(archived[0].0, "done");
        assert_eq!(archived[0].1, "done");
        assert_eq!(archived[1].0, "queued");
        assert_eq!(archived[1].1, "backlog");
        assert!(archived
            .iter()
            .all(|row| row.2.is_some() && row.3.is_some()));

        let original_table: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='kanban_tasks')",
        )
        .fetch_one(&pool)
        .await
        .expect("sqlite metadata");
        assert!(!original_table);
        let match_history: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='archived_kanban_match_outcomes')",
        )
        .fetch_one(&pool)
        .await
        .expect("sqlite metadata");
        let health_history: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='archived_kanban_health_events')",
        )
        .fetch_one(&pool)
        .await
        .expect("sqlite metadata");
        assert!(match_history && health_history);
    }

    #[tokio::test]
    async fn kanban_retirement_requires_non_backlog_work_to_be_resolved() {
        let pool = legacy_kanban_pool(&[("claimed", "claimed")]).await;
        let result = sqlx::raw_sql(include_str!("../migrations/023_retire_kanban.sql"))
            .execute(&pool)
            .await;
        assert!(result.is_err(), "claimed task must block retirement");

        let original_table: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='kanban_tasks')",
        )
        .fetch_one(&pool)
        .await
        .expect("sqlite metadata");
        assert!(
            original_table,
            "failed migration leaves active data in place"
        );
    }
}

#[cfg(test)]
#[path = "workflow_retirement_tests.rs"]
mod workflow_retirement_tests;
