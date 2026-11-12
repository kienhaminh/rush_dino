//! A command task's foreground CLI adapter never starts a host shell.
use rushdino_common::{
    commands::{cli_request, split_cli_words, CommandError, CommandResult, ErrorCode},
    AppError, Result,
};

impl super::CommandService {
    /// Literal product commands execute without a host shell or its temp-write fence.
    pub(crate) async fn invoke_management_cli(
        &self,
        agent: &rushdino_agent::caller::Caller,
        command: &str,
        timeout_secs: u64,
    ) -> Result<Option<CommandResult>> {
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
            Err(error) => {
                return Ok(Some(super::management::failed(
                    &request,
                    super::management::domain_error(error),
                )))
            }
        };
        if request.command_id == "run.wait"
            && request.arguments["id"].as_str() == agent.run.as_deref()
        {
            let result = super::management::failed(
                &request,
                CommandError::invalid("a run cannot wait for itself"),
            );
            rushdino_agent::managed_commands::settle(&request, &result).await?;
            return Ok(Some(result));
        }
        let result = match tokio::time::timeout(std::time::Duration::from_secs(timeout_secs),
            self.invoke_with_wait_execution(&principal, serde_json::json!(request), crate::run_operations::WaitExecution::ShellFree)).await {
            Ok(result) => result,
            Err(_) => super::management::failed(&request, CommandError::new(ErrorCode::TransportUnavailable,
                "managed command observation deadline elapsed; outcome unknown, do not start duplicate work")),
        };
        if let Err(error) = rushdino_agent::managed_commands::settle(&request, &result).await {
            tracing::warn!(%error, request_id=%request.request_id, "managed result could not be checkpointed; retained unknown intent");
        }
        Ok(Some(result))
    }

    pub(crate) async fn invoke_task_cli(
        &self,
        agent: &rushdino_agent::caller::Caller,
        command: &str,
    ) -> Result<CommandResult> {
        let run = agent
            .run
            .as_deref()
            .filter(|run| !run.is_empty())
            .ok_or_else(|| {
                AppError::Validation("command-task CLI requires its run identity".into())
            })?;
        if !self.run_is_command_task(run).await? {
            return Err(AppError::Validation(
                "command-task CLI requires a directly admitted task".into(),
            ));
        }
        let words = split_cli_words(command).ok_or_else(|| {
            AppError::Validation(
                "command tasks allow one literal rushdino catalog call, without shell syntax; use exec.process for contained processes"
                    .into(),
            )
        })?;
        if words.first().map(String::as_str) != Some("rushdino") {
            return Err(AppError::Validation(
                "command tasks allow the rushdino catalog only; use exec.process for contained processes".into(),
            ));
        }
        let args = &words[1..];
        if args
            .iter()
            .any(|arg| arg == "--args-file" || arg.starts_with("--args-file="))
        {
            return Err(AppError::Validation(
                "--args-file is unavailable in a command task; use --args-json".into(),
            ));
        }
        let action = args.iter().take_while(|arg| !arg.starts_with('-')).count();
        let id = args[..action].join(".");
        let principal = self.agent_principal(agent).await?;
        if principal.own_task().is_none_or(|task| task.run_id != run) {
            return Err(AppError::Validation(
                "command-task CLI identity does not own this task".into(),
            ));
        }
        let catalog = self.registry.catalog();
        let Some(contract) = catalog
            .command(&id)
            .filter(|contract| principal.sees(contract, principal.own_task()))
        else {
            return Ok(CommandResult::failed(
                Some(id.clone()),
                None,
                None,
                CommandError::new(ErrorCode::UnknownCommand, format!("unknown command {id}")),
            ));
        };
        let request = cli_request(
            contract,
            &args[action..],
            |_| {
                Err(CommandError::invalid(
                    "command tasks cannot read CLI argument files",
                ))
            },
            None,
        )
        .map_err(|error| AppError::Validation(error.message))?;
        Ok(self.invoke(&principal, request).await)
    }
}
