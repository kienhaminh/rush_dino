//! Product management adapters. The Run owner retains admission and replay.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{
    commands::{CommandError, CommandRequest, ErrorCode},
    error::RefusalKind,
    AppError,
};

use super::{registry::CommandOutcome, CommandHandler, Invocation};
use crate::{operator::OperatorIdentity, run_operations, runtime_state::RuntimeState};

pub(super) struct Command(pub &'static str);

pub(super) struct ManagementRuntime {
    pub runtime: Arc<RuntimeState>,
    pub operator: Arc<OperatorIdentity>,
}

#[async_trait]
impl CommandHandler for Command {
    fn command_id(&self) -> &'static str {
        self.0
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn execute(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        let management = &call.service.management_runtime;
        let logical_owner = run_operations::logical_owner(&management.operator.principal().id);
        let operation = match request.command_id.as_str() {
            "run.start" => {
                run_operations::start(
                    &management.runtime,
                    &logical_owner,
                    None,
                    &request.request_id,
                    super::parse_arguments(request.arguments.clone())?,
                )
                .await
            }
            "run.get" => {
                run_operations::get(
                    &management.runtime,
                    None,
                    super::parse_arguments(request.arguments.clone())?,
                )
                .await
            }
            "run.wait" => {
                run_operations::wait(
                    &management.runtime,
                    None,
                    super::parse_arguments(request.arguments.clone())?,
                )
                .await
            }
            _ => {
                return Err(CommandError::new(
                    ErrorCode::UnknownCommand,
                    "unknown management command",
                ));
            }
        }
        .map_err(domain_error)?;
        Ok(CommandOutcome::OwnerRun(operation))
    }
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
