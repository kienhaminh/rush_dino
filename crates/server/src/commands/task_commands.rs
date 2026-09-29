use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::Value;

use super::{admission::Mode, parse_arguments, CommandHandler, Invocation};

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
