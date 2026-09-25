//! Process-held dispatch ownership and read-only legacy drain checks.
use rushdino_common::{AppConfig, AppError, Result};
use sqlx::SqlitePool;
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
};

/// Never delete these files: replacing the inode would bypass another owner's lock.
/// All current servers participate: normal servers share, pilot owners exclude.
pub(super) struct DispatchOwnership {
    _files: Vec<File>,
}

impl DispatchOwnership {
    pub(super) fn acquire(home: &Path, database: &Path, exclusive: bool) -> Result<Self> {
        Self::acquire_named(home, database, ".dispatcher.lock", exclusive)
    }

    pub(super) fn acquire_graph(home: &Path, database: &Path) -> Result<Self> {
        Self::acquire_named(home, database, ".workflow-dispatcher.lock", true)
    }

    fn acquire_named(
        home: &Path,
        database: &Path,
        lock_name: &str,
        exclusive: bool,
    ) -> Result<Self> {
        std::fs::create_dir_all(home)?;
        let mut paths = vec![home.canonicalize()?.join(lock_name)];
        // Also exclude a second config home that points at the same database.
        if database != Path::new(":memory:") {
            let canonical = database.canonicalize()?;
            let mut name = canonical.as_os_str().to_os_string();
            name.push(lock_name);
            paths.push(name.into());
        }
        paths.sort();
        paths.dedup();
        let mut files = Vec::new();
        for path in paths {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            let lock = if exclusive {
                file.try_lock()
            } else {
                file.try_lock_shared()
            };
            match lock {
                Ok(()) => files.push(file),
                Err(TryLockError::WouldBlock) => return Err(AppError::PilotSetup {
                    code: "pilot_dispatcher_owned",
                    message: "Another server owns this home or database; stop and drain it before activation.",
                }),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(Self { _files: files })
    }
}

pub(crate) fn legacy_execution_blocked(config: &AppConfig) -> bool {
    config
        .orchestration
        .pilot
        .as_ref()
        .is_some_and(|p| p.enabled || p.exclusive)
}

/// Do not reconcile or rewrite anything here. Unknown states are unresolved.
pub(super) async fn legacy_is_unresolved(pool: &SqlitePool) -> Result<bool> {
    for query in [
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state NOT IN ('completed','failed','aborted') OR reason = 'server restarted before the run reached a terminal state' OR error = 'server restarted before the run reached a terminal state' OR error LIKE '%timed out%' OR error LIKE '%timeout%')",
        "SELECT EXISTS(SELECT 1 FROM archived_workflow_runs WHERE status NOT IN ('succeeded','failed'))",
        "SELECT EXISTS(SELECT 1 FROM archived_workflow_run_steps WHERE status NOT IN ('succeeded','failed','skipped') OR error LIKE '%timed out%' OR error LIKE '%timeout%')",
        "SELECT EXISTS(SELECT 1 FROM cron_job_runs r JOIN cron_jobs j ON j.id=r.job_id WHERE j.target_kind != 'work_run' AND (r.completed_at IS NULL OR r.status NOT IN ('ok','error','blocked')))",
        "SELECT EXISTS(SELECT 1 FROM cron_jobs WHERE state NOT IN ('active','paused','error'))",
        "SELECT EXISTS(SELECT 1 FROM archived_kanban_tasks WHERE status NOT IN ('backlog','done','failed'))",
    ] {
        if sqlx::query_scalar::<_, bool>(query).fetch_one(pool).await? {
            return Ok(true);
        }
    }
    // A failed shell tool may leave a child alive even when the enclosing chat completed.
    let shell_unknown: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tool_logs WHERE is_error != 0 AND (result LIKE '%timed out%' OR result LIKE '%timeout%'))")
        .fetch_one(pool).await?;
    if shell_unknown {
        return Ok(true);
    }
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM agent_messages WHERE state NOT IN ('processed','failed'))",
    )
    .fetch_one(pool)
    .await?
    {
        return Ok(true);
    }
    // Older deployments may have ACP tables. They are not part of current migrations.
    let has_acp: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'acp_sessions')",
    )
    .fetch_one(pool)
    .await?;
    if has_acp
        && sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM acp_sessions)")
            .fetch_one(pool)
            .await?
    {
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn cron_ok_without_completion_is_still_unresolved() {
        let pool = pool().await;
        sqlx::query("INSERT INTO cron_jobs (id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,state,created_at,updated_at) VALUES ('job','job','','every','{}','workflow','{}','active','now','now')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO cron_job_runs (id,job_id,status,trigger_kind,started_at,created_at) VALUES ('run','job','ok','manual','now','now')").execute(&pool).await.unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
        sqlx::query("UPDATE cron_job_runs SET completed_at='now'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!legacy_is_unresolved(&pool).await.unwrap());
        sqlx::query("UPDATE cron_jobs SET state='running'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn workflow_terminal_rows_are_allowed_but_unknown_and_timeout_are_not() {
        let pool = pool().await;
        sqlx::query("INSERT INTO archived_workflows (id,name,source,status,created_by,created_at,updated_at) VALUES ('w','w','user','active','user','now','now')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO archived_workflow_runs (id,workflow_id,status,triggered_by,started_at,completed_at) VALUES ('r','w','succeeded','user','now','now')").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO archived_workflow_run_steps (id,run_id,step_id,position,step_name,agent_id,status,completed_at) VALUES ('s','r','step',0,'s','agent','succeeded','now')").execute(&pool).await.unwrap();
        assert!(!legacy_is_unresolved(&pool).await.unwrap());
        sqlx::query("UPDATE archived_workflow_run_steps SET status='unexpected'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
        sqlx::query(
            "UPDATE archived_workflow_run_steps SET status='failed', error='script step timed out'",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn safely_archived_backlog_does_not_block_activation() {
        let pool = pool().await;
        sqlx::query("INSERT INTO archived_kanban_tasks (id,title,description,status,created_at,updated_at) VALUES ('old','old task','preserved task','backlog','now','now')")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!legacy_is_unresolved(&pool).await.unwrap());
        sqlx::query("UPDATE archived_kanban_tasks SET status='unknown' WHERE id='old'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn inbox_read_bit_never_proves_processing_completed() {
        let pool = pool().await;
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,read,created_at,state) VALUES ('m','one','two','message',1,'now','pending')").execute(&pool).await.unwrap();
        for state in ["pending", "processing", "unknown"] {
            sqlx::query("UPDATE agent_messages SET state=?")
                .bind(state)
                .execute(&pool)
                .await
                .unwrap();
            assert!(legacy_is_unresolved(&pool).await.unwrap());
        }
        for state in ["processed", "failed"] {
            sqlx::query("UPDATE agent_messages SET state=?")
                .bind(state)
                .execute(&pool)
                .await
                .unwrap();
            assert!(!legacy_is_unresolved(&pool).await.unwrap());
        }
    }

    #[tokio::test]
    async fn acp_completed_receipt_does_not_prove_bridge_process_exit() {
        let pool = pool().await;
        sqlx::query("CREATE TABLE acp_sessions (status TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO acp_sessions VALUES ('completed')")
            .execute(&pool)
            .await
            .unwrap();
        assert!(legacy_is_unresolved(&pool).await.unwrap());
    }
}
