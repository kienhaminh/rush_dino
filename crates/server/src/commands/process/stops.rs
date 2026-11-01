//! Stop triggers beyond `execution.cancel`: parent-run abort, grant
//! revocation, task and process expiry and the kill switch. Each requests
//! the same Supervisor stop with its own reason.
use std::{sync::Arc, time::Duration};

use sqlx::Row;

use super::reason;
use crate::commands::{task::passed, CommandService};

const SWEEP: Duration = Duration::from_millis(250);

impl CommandService {
    /// Parent-run abort stops the task's processes, then cancels the task
    /// and revokes its credential.
    pub async fn abort_run(&self, run_id: &str) -> rushdino_common::Result<()> {
        let task: Option<String> =
            sqlx::query_scalar("SELECT id FROM command_tasks WHERE run_id = ?")
                .bind(run_id)
                .fetch_optional(self.tasks.pool())
                .await?;
        if let Some(task) = task {
            self.processes.stop_task(&task, reason::PARENT_ABORT).await;
            self.tasks.revoke(&task).await?;
        }
        Ok(())
    }

    /// Checks live executions against their task, grant, deadlines and the
    /// kill switch; engaging the switch wakes it at once.
    pub(crate) fn start_stop_sweeper(self: &Arc<Self>) {
        let service = self.clone();
        let mut engaged = self.runtime.kill_switch.subscribe();
        tokio::spawn(async move {
            loop {
                if let Err(error) = service.sweep().await {
                    tracing::warn!(%error, "stop sweep failed");
                }
                tokio::select! {
                    () = tokio::time::sleep(SWEEP) => {}
                    changed = engaged.changed() => {
                        if changed.is_err() {
                            tokio::time::sleep(SWEEP).await;
                        }
                    }
                }
            }
        });
    }

    async fn sweep(&self) -> Result<(), sqlx::Error> {
        let rows = sqlx::query(
            "SELECT e.id, e.task_id, e.deadline_at, t.state AS task_state, t.deadline_at AS task_deadline, \
             g.revoked_at, EXISTS(SELECT 1 FROM conversations c WHERE c.id = t.conversation_id \
                AND c.project_id = t.project_id) OR EXISTS( \
               SELECT 1 FROM runtime_run_projects p WHERE p.run_id=t.run_id \
                    AND p.project_id=t.project_id AND p.origin_conversation_id=t.conversation_id \
             ) OR EXISTS( \
               SELECT 1 FROM workflow_script_bindings b \
               JOIN works w ON w.work_id=b.work_id AND w.owner_id=b.owner_id \
               JOIN workflow_attempts a ON a.attempt_id=b.attempt_id AND a.work_id=b.work_id AND a.owner_id=b.owner_id \
               JOIN work_project_context p ON p.work_id=b.work_id \
               WHERE b.task_id=t.id AND b.owner_id=t.owner_id AND b.project_id=t.project_id \
                 AND p.project_id=t.project_id AND w.conversation_id=t.conversation_id \
                 AND b.state IN ('prepared','running') AND a.status='running' \
                 AND w.state IN ('executing','waiting_for_input') AND w.reason<>'deleted' \
             ) AS bound \
             FROM command_executions e JOIN command_tasks t ON t.id = e.task_id \
             JOIN command_task_grants g ON g.task_id = t.id \
             WHERE e.state IN ('queued', 'running')",
        )
        .fetch_all(self.tasks.pool())
        .await?;
        let halted = self.runtime.kill_switch.engaged();
        for row in rows {
            let id: String = row.get("id");
            let task: String = row.get("task_id");
            let revoked = row.get::<Option<String>, _>("revoked_at").is_some()
                || row.get::<String, _>("task_state") == "cancelled";
            let unbound = !row.get::<bool, _>("bound");
            let expired = row.get::<String, _>("task_state") == "expired"
                || passed(&row.get::<String, _>("task_deadline"))
                || passed(&row.get::<String, _>("deadline_at"));
            let why = if halted {
                reason::KILL_SWITCH
            } else if revoked || unbound {
                reason::GRANT_REVOKED
            } else if expired {
                reason::DEADLINE
            } else {
                continue;
            };
            if let Err(error) = self.processes.stop(&task, &id, why, None).await {
                tracing::warn!(error = %error.message, id, why, "stop was not requested");
            }
            if unbound {
                self.tasks.revoke(&task).await?;
            }
        }
        Ok(())
    }
}
