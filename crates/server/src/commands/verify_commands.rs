use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use serde::Deserialize;
use serde_json::Value;

use super::{parse_arguments, tasks::task_not_found, CommandHandler, Invocation};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VerifyArgs {
    execution_id: String,
    expected_version: i64,
}

/// `execution.verify`: accepts no verdict; the runtime runs the pinned
/// checks and decides.
pub(super) struct Verify;

#[async_trait]
impl CommandHandler for Verify {
    fn command_id(&self) -> &'static str {
        "execution.verify"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn needs_admission(&self) -> bool {
        false
    }

    fn execution_id(&self, data: &Value) -> Option<String> {
        data["executionId"].as_str().map(str::to_owned)
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let args: VerifyArgs = parse_arguments(arguments)?;
        let task = call.task.ok_or_else(|| task_not_found("none"))?;
        if args.execution_id != task.task_id {
            return Err(CommandError::new(
                ErrorCode::NotFound,
                "executionId must name the calling task; only a task execution is verified",
            )
            .with_details(serde_json::json!({"executionId": args.execution_id})));
        }
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged; nothing is verified until the operator releases it",
            ));
        }
        let (Some(invocation), Some(service)) = (call.invocation_id, call.processes.service())
        else {
            return Err(CommandError::new(
                ErrorCode::ExecutionFailed,
                "the verification was not recorded",
            ));
        };
        let started = service
            .begin_verification(task, call.request_id, invocation, args.expected_version)
            .await?;
        let id = started["verificationId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        tokio::spawn(service.verify_task(task.clone(), id));
        Ok(started)
    }
}
