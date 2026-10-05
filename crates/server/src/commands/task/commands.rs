use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::commands::{
    admission::Mode, parse_arguments, verify::store_error, CommandHandler, CommandService,
    Invocation,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Join {
    mode: Mode,
    objective: Option<String>,
    checks: Option<Vec<Value>>,
    candidates: Option<Vec<Value>>,
    limits: Option<Value>,
}

/// `exec.task` inside a task: returns the current handle. Initial admission
/// is the operator route; re-activation never replaces the controller or
/// starts a fresh budget.
pub struct Task;

#[async_trait]
impl CommandHandler for Task {
    fn command_id(&self) -> &'static str {
        "exec.task"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let join: Join = parse_arguments(arguments)?;
        join.mode.require_reasoning()?;
        let Some(task) = call.task else {
            return Err(CommandError::new(
                ErrorCode::TaskNotFound,
                "no task is bound; initial admission requires an authenticated operator and Project",
            ));
        };
        if join.objective.is_some()
            || join.checks.is_some()
            || join.candidates.is_some()
            || join.limits.is_some()
        {
            return Err(CommandError::new(
                ErrorCode::TaskActive,
                "the task is active; its objective, checks and limits cannot be replaced",
            )
            .with_details(serde_json::json!({"taskId": task.task_id})));
        }
        call.tasks.snapshot(&task.task_id).await
    }
}

impl CommandService {
    /// The task as an execution: lifecycle, consumption, the latest
    /// verification in full and every earlier one in summary.
    pub(crate) async fn task_view(&self, task_id: &str) -> Result<Value, CommandError> {
        let mut view = self.tasks.snapshot(task_id).await?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM command_verifications WHERE task_id = ? ORDER BY created_at, rowid",
        )
        .bind(task_id)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let mut history = Vec::new();
        for id in &ids {
            let v = self.verification_view(id).await?;
            history.push(json!({
                "verificationId": v["verificationId"],
                "state": v["state"],
                "outcome": v["outcome"],
                "taskState": v["taskState"],
                "createdAt": v["createdAt"],
                "settledAt": v["settledAt"],
            }));
        }
        view["executionId"] = json!(task_id);
        view["kind"] = json!("task");
        view["verification"] = match ids.last() {
            Some(id) => self.verification_view(id).await?,
            None => Value::Null,
        };
        view["verifications"] = json!(history);
        Ok(view)
    }
}
