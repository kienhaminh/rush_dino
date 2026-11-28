//! Product management adapters. The Run owner retains admission and replay.
use async_trait::async_trait;
use rushdino_common::{
    commands::{CommandError, CommandRequest, CommandResult, CommandStatus, ErrorCode, Recovery},
    error::RefusalKind,
    AppError,
};
use serde_json::json;

use super::{CommandHandler, Invocation};
use crate::run_operations::{self, WaitExecution};

pub(super) struct Command(pub &'static str);

pub(super) struct ManagementRuntime {
    pub runtime: std::sync::Weak<crate::runtime_state::RuntimeState>,
    pub operator: std::sync::Weak<crate::operator::OperatorIdentity>,
}

#[async_trait]
impl CommandHandler for Command {
    fn command_id(&self) -> &'static str {
        self.0
    }
    fn contract_version(&self) -> u32 {
        1
    }

    async fn invoke(&self, call: &Invocation<'_>, request: &CommandRequest) -> CommandResult {
        match call
            .service
            .invoke_management(call.caller, request, call.wait_execution)
            .await
        {
            Ok(result) if result.error.is_none() => {
                let mut bounded = super::pipeline::bounded(request, result.data);
                bounded.status = result.status;
                bounded.replayed = result.replayed;
                bounded
            }
            Ok(result) => result,
            Err(error) => failed(request, error),
        }
    }
}

impl super::CommandService {
    pub(crate) async fn invoke_management(
        &self,
        principal: &super::Caller,
        request: &CommandRequest,
        execution: WaitExecution,
    ) -> Result<CommandResult, CommandError> {
        let (state, operator) = self
            .management_runtime
            .get()
            .and_then(|management| {
                Some((
                    management.runtime.upgrade()?,
                    management.operator.upgrade()?,
                ))
            })
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::TransportUnavailable,
                    "management runtime is unavailable",
                )
            })?;
        let caller = principal.domain_caller();
        let owner = &operator.principal().id;
        let identity = caller.map(|caller| {
            json!({
                "actor":caller.actor, "turn":caller.turn, "session":caller.session,
                "run":caller.run, "rootSession":caller.root_session, "rootRun":caller.root_run,
                "conversation":caller.conversation, "rootConversation":caller.root_conversation,
            })
        });
        let logical_owner =
            rushdino_common::digest::sha256_hex(json!([owner, identity]).to_string());
        let operation = match request.command_id.as_str() {
            "run.start" => {
                run_operations::start(
                    &state,
                    &logical_owner,
                    caller,
                    &request.request_id,
                    super::parse_arguments(request.arguments.clone())?,
                )
                .await
            }
            "run.get" => {
                run_operations::get(
                    &state,
                    caller,
                    super::parse_arguments(request.arguments.clone())?,
                )
                .await
            }
            "run.wait" => {
                run_operations::wait(
                    &state,
                    caller,
                    super::parse_arguments(request.arguments.clone())?,
                    execution,
                )
                .await
            }
            _ => {
                return Err(CommandError::new(
                    ErrorCode::UnknownCommand,
                    "unknown management command",
                ))
            }
        }
        .map_err(domain_error)?;
        if operation.status == CommandStatus::Unknown {
            let mut error = CommandError::new(
                ErrorCode::TransportUnavailable,
                "outcome unknown; reconcile this request without starting new work",
            );
            error.recovery = Recovery::InspectState;
            error.details =
                json!({"id":request.arguments.get("id"), "requestId":request.request_id});
            return Ok(failed(request, error));
        }
        let mut result = CommandResult::succeeded(request, json!(operation.data));
        result.status = operation.status;
        result.replayed = operation.replayed;
        Ok(result)
    }
}

pub(super) fn failed(request: &CommandRequest, mut error: CommandError) -> CommandResult {
    if error.code == ErrorCode::TransportUnavailable {
        error.recovery = Recovery::InspectState;
    }
    CommandResult::failed(
        Some(request.command_id.clone()),
        Some(request.contract_version),
        Some(request.request_id.clone()),
        error,
    )
}

pub(super) fn domain_error(error: AppError) -> CommandError {
    let code = match &error {
        AppError::Validation(_) => ErrorCode::InvalidArguments,
        AppError::NotFound(_) => ErrorCode::NotFound,
        AppError::Conflict(message) if message == "version_conflict" => ErrorCode::VersionConflict,
        AppError::Conflict(message)
            if matches!(
                message.as_str(),
                "command_content_conflict" | "request_content_conflict"
            ) =>
        {
            ErrorCode::RequestConflict
        }
        AppError::Conflict(_) => ErrorCode::ContentConflict,
        AppError::Refused {
            kind: RefusalKind::Forbidden,
            ..
        } => ErrorCode::CapabilityDenied,
        AppError::Refused {
            kind: RefusalKind::Conflict,
            ..
        } => ErrorCode::ContentConflict,
        AppError::Refused { .. } => ErrorCode::InvalidArguments,
        AppError::Halted(..) => ErrorCode::Halted,
        AppError::Db(_) | AppError::Io(_) => {
            tracing::warn!(%error, "management persistence outcome could not be confirmed");
            return CommandError::new(
                ErrorCode::TransportUnavailable,
                "management persistence outcome is unknown",
            );
        }
        _ => ErrorCode::ExecutionFailed,
    };
    CommandError::new(code, error.to_string())
}
