//! One request from envelope to result: validate, admit and execute.
use rushdino_common::commands::{
    CommandContract, CommandError, CommandRequest, CommandResult, ErrorCode, PROTOCOL_VERSION,
};
use serde_json::{json, Value};

use super::{Availability, Caller, CommandService, Invocation};

const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
/// Result data above this size is replaced by a truncation marker.
const INLINE_MAX_BYTES: usize = 256 * 1024;

impl CommandService {
    /// Admit one request for `caller`; every failure is an envelope.
    pub async fn invoke(&self, caller: &Caller, request: Value) -> CommandResult {
        self.invoke_with_wait_execution(
            caller,
            request,
            crate::run_operations::WaitExecution::Shell,
        )
        .await
    }

    pub(crate) async fn invoke_with_wait_execution(
        &self,
        caller: &Caller,
        request: Value,
        wait_execution: crate::run_operations::WaitExecution,
    ) -> CommandResult {
        let command_id = request["commandId"].as_str().map(str::to_owned);
        let version = request["contractVersion"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok());
        let request_id = request["requestId"].as_str().map(str::to_owned);
        let mut parsed: CommandRequest = match serde_json::from_value(request) {
            Ok(parsed) => parsed,
            Err(error) => {
                return CommandResult::failed(
                    command_id,
                    version,
                    request_id,
                    CommandError::invalid(format!("invalid request envelope: {error}")),
                );
            }
        };
        if let Some(contract) = self.registry.catalog().command(&parsed.command_id) {
            parsed.arguments = contract.canonical_arguments(parsed.arguments);
        }
        let fail = |error| {
            CommandResult::failed(
                Some(parsed.command_id.clone()),
                Some(parsed.contract_version),
                Some(parsed.request_id.clone()),
                error,
            )
        };
        if parsed.task_id.is_some() {
            return fail(CommandError::invalid(
                "commands do not take a taskId; use arguments.id",
            ));
        }
        let call = Invocation {
            service: self,
            wait_execution,
            caller,
            request_id: &parsed.request_id,
            registry: &self.registry,
            runtime: &self.runtime,
        };
        let mut result = match self.admit(&call, &parsed).await {
            Ok(result) => result,
            Err(error) => {
                let mut result = fail(error);
                result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
                result
            }
        };
        if result.trace.is_none() {
            result.trace = call.trace();
        }
        self.redactor.redact_result(&mut result);
        result
    }

    fn validate_contract(
        &self,
        contract: &CommandContract,
        request: &CommandRequest,
    ) -> Result<(), CommandError> {
        if contract.contract_version != request.contract_version {
            return Err(unsupported_version(contract, request.contract_version));
        }
        match self.registry.availability(contract) {
            Availability::Available => Ok(()),
            Availability::Reserved => Err(CommandError::new(
                ErrorCode::CommandUnavailable,
                format!("{} is reserved and not executable", contract.id),
            )),
        }
    }
}

fn validate_request(request: &CommandRequest) -> Result<(), CommandError> {
    if request.protocol_version != PROTOCOL_VERSION {
        return Err(CommandError::new(
            ErrorCode::UnsupportedProtocolVersion,
            format!(
                "protocol version {} is not supported",
                request.protocol_version
            ),
        )
        .with_details(json!({"supported": [PROTOCOL_VERSION]})));
    }
    if request.request_id.trim().is_empty() || request.request_id.len() > MAX_REQUEST_ID_LEN {
        return Err(CommandError::invalid("requestId must be 1-128 characters"));
    }
    if !request.arguments.is_object() {
        return Err(CommandError::invalid("arguments must be a JSON object"));
    }
    if request.arguments.to_string().len() > MAX_ARGUMENT_BYTES {
        return Err(CommandError::new(
            ErrorCode::PayloadTooLarge,
            format!("arguments exceed {MAX_ARGUMENT_BYTES} bytes"),
        ));
    }
    Ok(())
}

impl CommandService {
    async fn admit(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandResult, CommandError> {
        validate_request(request)?;
        let contract = self
            .registry
            .catalog()
            .command(&request.command_id)
            .filter(|contract| call.sees(contract))
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::UnknownCommand,
                    format!("unknown command {}", request.command_id),
                )
            })?;
        self.validate_contract(contract, request)?;
        let handler = self.registry.handlers.get(&contract.id).ok_or_else(|| {
            CommandError::new(ErrorCode::ExecutionFailed, "command handler is missing")
        })?;
        let mut result = handler.invoke(call, request).await;
        result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
        Ok(result)
    }
}

pub(super) fn unsupported_version(contract: &CommandContract, requested: u32) -> CommandError {
    CommandError::new(
        ErrorCode::UnsupportedContractVersion,
        format!(
            "{} v{requested} is not supported; this runtime serves v{}",
            contract.id, contract.contract_version
        ),
    )
    .with_details(json!({"supported": [contract.contract_version]}))
}

/// A succeeded result whose data fits the inline bound; larger data is replaced by a marker.
pub(super) fn bounded(request: &CommandRequest, data: Value) -> CommandResult {
    let mut result = CommandResult::succeeded(request, Value::Null);
    let size = data.to_string().len();
    if size <= INLINE_MAX_BYTES {
        result.truncated = data["truncated"] == Value::Bool(true);
        result.data = data;
    } else {
        result.truncated = true;
        result.data = json!({"truncated": true, "originalBytes": size});
    }
    result
}
