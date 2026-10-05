//! Ends verifications a previous server left running and releases settled snapshot copies.
use std::{sync::Arc, time::Duration};

use super::copies_root;
use crate::commands::{
    process::reason,
    tasks::{now, MAY_ACT},
    CommandService,
};

const RELEASE_POLL: Duration = Duration::from_secs(1);

impl CommandService {
    /// Verifications a previous server left running end as interrupted and
    /// hand their task back to the agent. Their executions stay with
    /// execution recovery: the checks are stopped, never relaunched, and a
    /// read-only copy is removed only once nothing of its task may act.
    pub async fn recover_verifications(self: &Arc<Self>) {
        let pool = self.tasks.pool();
        let running: Vec<(String, String)> = match sqlx::query_as(
            "SELECT id, task_id FROM command_verifications WHERE state = 'running'",
        )
        .fetch_all(pool)
        .await
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(%error, "verification recovery failed");
                return;
            }
        };
        for (id, task_id) in running {
            let settled: Result<(), sqlx::Error> = async {
                let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
                sqlx::query(
                    "UPDATE command_tasks SET state = 'awaiting_agent', version = version + 1, updated_at = ? \
                     WHERE id = ? AND state = 'verifying'",
                )
                .bind(now())
                .bind(&task_id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "UPDATE command_verification_checks SET result = 'incomplete', finished_at = ? \
                     WHERE verification_id = ? AND result = 'running'",
                )
                .bind(now())
                .bind(&id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "UPDATE command_verifications SET state = 'failed', outcome = 'interrupted', \
                     task_state = (SELECT state FROM command_tasks WHERE id = ?), settled_at = ? \
                     WHERE id = ? AND state = 'running'",
                )
                .bind(&task_id)
                .bind(now())
                .bind(&id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await
            }
            .await;
            if let Err(error) = settled {
                tracing::error!(%error, id, "interrupted verification was not settled");
            }
            self.processes.stop_task(&task_id, reason::HOST_LOST).await;
        }
        let service = self.clone();
        tokio::spawn(async move { service.release_copies().await });
    }

    /// Removes the read-only copies of this runtime's settled verifications
    /// once no process of their task may still act in them.
    pub(super) async fn release_copies(&self) {
        let Ok(entries) = std::fs::read_dir(copies_root()) else {
            return;
        };
        let mut pending: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        while !pending.is_empty() {
            let mut left = Vec::new();
            for id in pending {
                let held: Result<Option<bool>, sqlx::Error> = sqlx::query_scalar(&format!(
                    "SELECT v.state = 'running' OR EXISTS(SELECT 1 FROM command_executions e \
                     WHERE e.task_id = v.task_id AND {MAY_ACT}) FROM command_verifications v WHERE v.id = ?"
                ))
                .bind(&id)
                .fetch_optional(self.tasks.pool())
                .await;
                match held {
                    Ok(None) => {}
                    Ok(Some(false)) => {
                        let _ = std::fs::remove_dir_all(copies_root().join(&id));
                    }
                    Ok(Some(true)) => left.push(id),
                    Err(error) => {
                        tracing::warn!(%error, id, "verification copy release failed");
                        left.push(id);
                    }
                }
            }
            pending = left;
            if !pending.is_empty() {
                tokio::time::sleep(RELEASE_POLL).await;
            }
        }
    }
}
