use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use sqlx::SqlitePool;

use rushdino_common::Result;

/// Hook interface for capturing session lineage and child task execution
/// Parameters passed when starting a child execution run.
#[derive(Debug, Clone)]
pub struct ChildRunStartParams<'a> {
    pub run_id: &'a str,
    pub child_session_id: &'a str,
    pub title: &'a str,
    pub input_text: &'a str,
    pub parent_session_id: Option<&'a str>,
    pub parent_run_id: Option<&'a str>,
    pub source: &'a str,
}

/// Hook interface for capturing session lineage and child task execution
/// triggered by agent tools (e.g. `delegate`, `session_manage`, `session_send`).
#[async_trait]
pub trait ToolSessionHook: Send + Sync {
    /// Records lineage between a parent session and a newly created/referenced child session.
    async fn on_session_created(
        &self,
        child_session_id: &str,
        parent_session_id: Option<&str>,
    ) -> Result<()>;

    /// Records the start of a child execution run (e.g. sub-agent delegation turn).
    async fn on_child_run_started(&self, params: ChildRunStartParams<'_>) -> Result<()>;

    /// Records the completion or error of a child execution run.
    async fn on_child_run_completed(
        &self,
        run_id: &str,
        output_text: Option<&str>,
        error: Option<&str>,
    ) -> Result<()>;
}

/// SQLite-backed implementation of [`ToolSessionHook`].
pub struct RuntimeSessionHook {
    pool: Arc<SqlitePool>,
}

impl RuntimeSessionHook {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ToolSessionHook for RuntimeSessionHook {
    async fn on_session_created(
        &self,
        child_session_id: &str,
        parent_session_id: Option<&str>,
    ) -> Result<()> {
        let Some(parent_id) = parent_session_id else {
            return Ok(());
        };
        if parent_id == child_session_id {
            return Ok(());
        }

        sqlx::query(
            "UPDATE conversations \
             SET parent_id = ?1 \
             WHERE id = ?2 AND (parent_id IS NULL OR parent_id = '')",
        )
        .bind(parent_id)
        .bind(child_session_id)
        .execute(self.pool.as_ref())
        .await?;

        Ok(())
    }

    async fn on_child_run_started(&self, params: ChildRunStartParams<'_>) -> Result<()> {
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            r#"
            INSERT OR REPLACE INTO runtime_runs (
              id, kind, state, source, session_id, conversation_id, title, input_text,
              output_text, provider, model, fallback_profile_id, queue_position, active_tool,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, error,
              abort_requested, trace_id, parent_session_id, parent_run_id, created_at, started_at, completed_at, updated_at
            ) VALUES (
              ?1, 'assistant', 'running', ?2, ?3, ?3, ?4, ?5,
              NULL, 'internal', 'agent', NULL, NULL, NULL,
              'allow', 'not_required', 'unknown', 'workspace', NULL, NULL,
              0, NULL, ?6, ?7, ?8, ?8, NULL, ?8
            )
            "#,
        )
        .bind(params.run_id)
        .bind(params.source)
        .bind(params.child_session_id)
        .bind(params.title)
        .bind(params.input_text)
        .bind(params.parent_session_id)
        .bind(params.parent_run_id)
        .bind(&now)
        .execute(self.pool.as_ref())
        .await?;

        Ok(())
    }

    async fn on_child_run_completed(
        &self,
        run_id: &str,
        output_text: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let state = if error.is_some() {
            "failed"
        } else {
            "completed"
        };

        sqlx::query(
            r#"
            UPDATE runtime_runs
            SET state = ?1,
                output_text = COALESCE(?2, output_text),
                error = ?3,
                completed_at = ?4,
                updated_at = ?4
            WHERE id = ?5
            "#,
        )
        .bind(state)
        .bind(output_text)
        .bind(error)
        .bind(&now)
        .bind(run_id)
        .execute(self.pool.as_ref())
        .await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::db::run_migrations;
    use sqlx::sqlite::SqliteConnectOptions;
    use std::str::FromStr;

    async fn make_test_pool() -> Arc<SqlitePool> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
        run_migrations(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn hook_records_session_lineage_and_child_run() {
        let pool = make_test_pool().await;
        let hook = RuntimeSessionHook::new(pool.clone());

        // Create parent & child conversations
        sqlx::query(
            "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source) \
             VALUES ('parent-1', 'Parent Session', '2026-10-06T12:00:00Z', '2026-10-06T12:00:00Z', 'agent', 'local', 'agent')"
        )
        .execute(pool.as_ref())
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO conversations (id, title, created_at, updated_at, kind, owner_id, source) \
             VALUES ('child-1', 'Child Session', '2026-10-06T12:01:00Z', '2026-10-06T12:01:00Z', 'agent', 'local', 'agent')"
        )
        .execute(pool.as_ref())
        .await
        .unwrap();

        // 1. Lineage hook
        hook.on_session_created("child-1", Some("parent-1"))
            .await
            .unwrap();

        let parent_id: Option<String> =
            sqlx::query_scalar("SELECT parent_id FROM conversations WHERE id = 'child-1'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(parent_id.as_deref(), Some("parent-1"));

        // 2. Run started hook
        hook.on_child_run_started(ChildRunStartParams {
            run_id: "run-c1",
            child_session_id: "child-1",
            title: "Specialist Task",
            input_text: "Analyze data",
            parent_session_id: Some("parent-1"),
            parent_run_id: Some("run-p1"),
            source: "tool:delegate",
        })
        .await
        .unwrap();

        let run_row = sqlx::query(
            "SELECT state, parent_session_id, parent_run_id, source FROM runtime_runs WHERE id = 'run-c1'"
        )
        .fetch_one(pool.as_ref())
        .await
        .unwrap();

        use sqlx::Row;
        assert_eq!(run_row.get::<String, _>("state"), "running");
        assert_eq!(
            run_row
                .get::<Option<String>, _>("parent_session_id")
                .as_deref(),
            Some("parent-1")
        );
        assert_eq!(
            run_row.get::<Option<String>, _>("parent_run_id").as_deref(),
            Some("run-p1")
        );
        assert_eq!(run_row.get::<String, _>("source"), "tool:delegate");

        // 3. Run completed hook
        hook.on_child_run_completed("run-c1", Some("Analysis result"), None)
            .await
            .unwrap();

        let completed_row = sqlx::query(
            "SELECT state, output_text, completed_at FROM runtime_runs WHERE id = 'run-c1'",
        )
        .fetch_one(pool.as_ref())
        .await
        .unwrap();

        assert_eq!(completed_row.get::<String, _>("state"), "completed");
        assert_eq!(
            completed_row
                .get::<Option<String>, _>("output_text")
                .as_deref(),
            Some("Analysis result")
        );
        assert!(completed_row
            .get::<Option<String>, _>("completed_at")
            .is_some());
    }
}
