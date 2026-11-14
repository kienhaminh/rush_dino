//! Product management adapters. The Run owner retains admission and replay.
use async_trait::async_trait;
use rushdino_common::commands::{cli_request, split_cli_words};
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

impl super::CommandService {
    /// Literal product commands execute without a host shell or its temp-write fence.
    pub(crate) async fn invoke_management_cli(
        &self,
        agent: &rushdino_agent::caller::Caller,
        command: &str,
        timeout_secs: u64,
    ) -> rushdino_common::Result<Option<CommandResult>> {
        let Some(words) = split_cli_words(command) else {
            return Ok(None);
        };
        if words.first().map(String::as_str) != Some("rushdino") {
            return Ok(None);
        }
        let args = &words[1..];
        let action = args.iter().take_while(|arg| !arg.starts_with('-')).count();
        let id = args[..action].join(".");
        let Some(contract) = self
            .registry
            .catalog()
            .command(&id)
            .filter(|contract| contract.domain_owned())
        else {
            return Ok(None);
        };
        if args[action..]
            .iter()
            .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
        {
            return Ok(None);
        }
        let fallback = if contract.effects == [rushdino_common::commands::Effect::Observation] {
            Some(uuid::Uuid::new_v4().to_string())
        } else {
            rushdino_agent::managed_commands::call_identity().map(|identity| {
                rushdino_common::digest::sha256_hex(serde_json::json!(identity).to_string())
            })
        };
        let request = match cli_request(
            contract,
            &args[action..],
            |_| {
                Err(CommandError::invalid(
                    "managed calls use inline JSON, not argument files",
                ))
            },
            fallback.as_deref(),
        ) {
            Ok(request) => {
                serde_json::from_value::<rushdino_common::commands::CommandRequest>(request)
                    .map_err(|_| AppError::Validation("invalid managed command request".into()))?
            }
            Err(error) => {
                return Ok(Some(CommandResult::failed(
                    Some(id),
                    Some(contract.contract_version),
                    None,
                    error,
                )))
            }
        };
        let principal = self.agent_principal(agent).await?;
        let request = match rushdino_agent::managed_commands::prepare(agent, request.clone()).await
        {
            Ok(request) => request,
            Err(error) => return Ok(Some(failed(&request, domain_error(error)))),
        };
        if request.command_id == "run.wait"
            && request.arguments["id"].as_str() == agent.run.as_deref()
        {
            let result = failed(
                &request,
                CommandError::invalid("a run cannot wait for itself"),
            );
            rushdino_agent::managed_commands::settle(&request, &result).await?;
            return Ok(Some(result));
        }
        let result = match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs),
            self.invoke_with_wait_execution(&principal, serde_json::json!(request), crate::run_operations::WaitExecution::ShellFree)).await {
            Ok(result) => result,
            Err(_) => failed(&request, CommandError::new(ErrorCode::TransportUnavailable,
                "managed command observation deadline elapsed; outcome unknown, do not start duplicate work")),
        };
        if let Err(error) = rushdino_agent::managed_commands::settle(&request, &result).await {
            tracing::warn!(%error, request_id=%request.request_id, "managed result could not be checkpointed; retained unknown intent");
        }
        Ok(Some(result))
    }
}
