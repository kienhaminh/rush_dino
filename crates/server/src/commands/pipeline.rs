//! One request from envelope to result: validate, bind the task, admit, execute and bound the result.
use rushdino_common::commands::{
    CommandContract, CommandError, CommandRequest, CommandResult, Effect, ErrorCode,
    PROTOCOL_VERSION,
};
use serde_json::{json, Value};

use super::{
    artifact, task, Availability, Caller, CommandHandler, CommandService, Invocation, TaskBinding,
};

const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
/// Commands a verifying or verified task still answers.
const OBSERVE_AFTER_ADMISSION: [&str; 4] = [
    "execution.get",
    "execution.wait",
    "artifact.get",
    "artifact.list",
];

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
        let domain_owned = self
            .registry
            .catalog()
            .command(&parsed.command_id)
            .is_some_and(CommandContract::domain_owned);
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
        let access = if OBSERVE_AFTER_ADMISSION.contains(&parsed.command_id.as_str()) {
            task::Access::Observe
        } else {
            task::Access::Admit
        };
        let task = if domain_owned {
            if parsed.task_id.is_some() {
                return fail(CommandError::invalid(
                    "product commands do not take a command-task taskId; use arguments.id",
                ));
            }
            None
        } else {
            match self
                .bind_task(caller, parsed.task_id.as_deref(), access)
                .await
            {
                Ok(task) => task,
                Err(error) => return fail(error),
            }
        };
        let call = Invocation {
            service: self,
            wait_execution,
            caller,
            request_id: &parsed.request_id,
            task: task.as_ref(),
            registry: &self.registry,
            runtime: &self.runtime,
            tasks: &self.tasks,
            artifacts: &self.artifacts,
            processes: &self.processes,
            invocation_id: None,
            request: None,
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
        self.artifacts.redactor().redact_result(&mut result);
        result
    }

    /// The task a request runs under: the caller's own, or one the operator
    /// names. A model or task can never name another task.
    pub(crate) async fn bind_task(
        &self,
        caller: &Caller,
        requested: Option<&str>,
        access: task::Access,
    ) -> Result<Option<TaskBinding>, CommandError> {
        let binding = match (caller.own_task(), requested) {
            (Some(own), Some(requested)) if own.task_id != requested => {
                return Err(task::task_not_found(requested));
            }
            (Some(own), _) => Some(own.clone()),
            (None, Some(requested)) if matches!(caller, Caller::Operator) => {
                Some(self.tasks.for_operator(requested).await?)
            }
            (None, Some(requested)) => return Err(task::task_not_found(requested)),
            (None, None) => None,
        };
        if let Some(binding) = &binding {
            self.tasks.check_live(binding, access).await?;
            if binding.catalog_hash != self.registry.catalog().hash() {
                return Err(CommandError::new(
                    ErrorCode::UnsupportedContractVersion,
                    "the task was admitted under another command catalog",
                )
                .with_details(json!({
                    "pinnedCatalogHash": binding.catalog_hash,
                    "runtimeCatalogHash": self.registry.catalog().hash(),
                })));
            }
        }
        Ok(binding)
    }

    /// Envelope checks shared by invocation and initial admission.
    pub(super) fn validate_envelope(
        &self,
        contract: &CommandContract,
        request: &CommandRequest,
    ) -> Result<(), CommandError> {
        validate_request(request)?;
        self.validate_contract(contract, request)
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
            Availability::BackendUnavailable => Err(CommandError::new(
                ErrorCode::SandboxUnavailable,
                format!(
                    "{} needs a confinement backend that is not qualified",
                    contract.id
                ),
            )
            .with_details(json!({"backend": contract.backend}))),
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
        let digest = call.task.map(|task| {
            let mut scoped = request.clone();
            scoped.task_id = Some(task.task_id.clone());
            scoped.payload_digest()
        });
        if let (Some(task), Some(digest)) = (call.task, &digest) {
            if let Some(replay) = self
                .tasks
                .prior_invocation(&task.task_id, &request.request_id, digest)
                .await?
            {
                return Ok(replay);
            }
        }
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
        let Some(task) = call.task else {
            let mut result = handler.invoke(call, request).await;
            result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
            return Ok(result);
        };
        let observation = contract.effects == [Effect::Observation];
        if acts(contract) {
            self.tasks.check_continuable(&task.task_id).await?;
        }
        let digest = digest.unwrap_or_default();
        let _slot = if observation {
            Some(
                self.observations
                    .acquire(&task.task_id, &request.request_id)?,
            )
        } else {
            None
        };
        execute(
            call,
            handler.as_ref(),
            request,
            task::NewInvocation {
                task_id: &task.task_id,
                request_id: &request.request_id,
                command: (&contract.id, contract.contract_version),
                digest: &digest,
                principal: call.caller.label(),
                reserve: !observation && handler.needs_admission(),
                trace: call.caller.trace_parent(),
            },
        )
        .await
    }
}

/// Whether the command acts on the project or its processes; stopping is
/// never counted, so an interrupted task can always be stopped.
fn acts(contract: &CommandContract) -> bool {
    contract.id != "execution.cancel"
        && contract
            .effects
            .iter()
            .any(|e| matches!(e, Effect::ProcessExecution | Effect::ProjectModification))
}

/// Records one task invocation, runs it and settles its receipt.
async fn execute(
    call: &Invocation<'_>,
    handler: &dyn CommandHandler,
    request: &CommandRequest,
    new: task::NewInvocation<'_>,
) -> Result<CommandResult, CommandError> {
    let task_id = new.task_id;
    let digest = new.digest;
    let invocation = match call.tasks.begin_invocation(new).await? {
        task::Begin::Replay(result) => return Ok(*result),
        task::Begin::Fresh(invocation) => invocation,
    };
    let call = Invocation {
        invocation_id: Some(&invocation),
        request: Some((&request.request_id, digest)),
        ..*call
    };
    let mut result = handler.invoke(&call, request).await;
    call.artifacts.redactor().redact_result(&mut result);
    result.invocation_id = Some(invocation.clone());
    result.trace = call.trace();
    call.tasks
        .settle_invocation(task_id, &request.request_id, &result)
        .await;
    Ok(result)
}

/// A succeeded result whose data fits the inline bound; larger data is
/// stored as a task artifact and referenced. Status and error stay inline.
pub(super) async fn bounded<H: CommandHandler + ?Sized>(
    call: &Invocation<'_>,
    contract: &CommandContract,
    handler: &H,
    request: &CommandRequest,
    data: Value,
) -> CommandResult {
    let mut result = CommandResult::succeeded(request, Value::Null);
    result.artifacts = handler.artifacts(&data);
    if let Some(execution) = handler.execution_id(&data) {
        result.status = rushdino_common::commands::CommandStatus::Accepted;
        result.execution_id = Some(execution);
    }
    result.replayed = handler.replayed(&data);
    result.truncated = data["truncated"] == Value::Bool(true);
    let raw_bytes = data.to_string().into_bytes();
    if contract.scope == "artifact" || raw_bytes.len() <= call.artifacts.inline_max() {
        result.data = data;
        return result;
    }
    let size = call
        .artifacts
        .redact_for_storage("application/json", raw_bytes.clone())
        .0
        .len();
    result.truncated = true;
    let (Some(task), Some(invocation)) = (call.task, call.invocation_id) else {
        result.data = json!({"truncated": true, "originalBytes": size, "artifact": null, "reason": "no_task"});
        return result;
    };
    let stored = call
        .artifacts
        .put(artifact::NewArtifact {
            task,
            invocation_id: invocation,
            producer: &contract.id,
            bytes: raw_bytes,
            mime_type: "application/json",
            encoding: artifact::Encoding::Utf8,
            display_name: Some(&format!("{} result", contract.id)),
        })
        .await;
    result.data = match stored {
        Ok(stored) => {
            let reference = artifact::reference(&stored.row);
            result.artifacts.push(reference.clone());
            json!({"truncated": true, "originalBytes": stored.size, "artifact": reference})
        }
        Err(error) => json!({
            "truncated": true,
            "originalBytes": size,
            "artifact": null,
            "reason": error.code,
        }),
    };
    result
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
