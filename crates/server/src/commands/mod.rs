//! Command admission shared by the HTTP routes, the CLI and the agent tool.
mod catalog_commands;
pub(crate) mod http;
mod system_commands;

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use async_trait::async_trait;
use rushdino_common::commands::{
    Audience, Catalog, CommandContract, CommandError, CommandRequest, CommandResult, Declared,
    ErrorCode, PROTOCOL_VERSION,
};
use serde_json::{json, Value};

const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
const AGENT_CAPABILITIES: [&str; 4] =
    ["catalog.read", "system.read", "exec.process", "exec.script"];
const DELEGATED_CAPABILITIES: [&str; 2] = ["catalog.read", "system.read"];

/// The authenticated principal behind an invocation, derived from the
/// transport or broker context.
#[derive(Debug, Clone)]
pub enum Caller {
    Operator,
    AgentRun {
        run_id: String,
        tool_call_id: String,
        delegated: bool,
        project_id: Option<String>,
    },
}

impl Caller {
    fn holds(&self, capability: &str) -> bool {
        match self {
            Self::Operator => true,
            Self::AgentRun {
                delegated: false, ..
            } => AGENT_CAPABILITIES.contains(&capability),
            Self::AgentRun {
                delegated: true, ..
            } => DELEGATED_CAPABILITIES.contains(&capability),
        }
    }

    fn sees(&self, contract: &CommandContract) -> bool {
        let audience = matches!(self, Self::Operator) || contract.audience == Audience::Task;
        audience
            && contract
                .required_capabilities
                .iter()
                .all(|capability| self.holds(capability))
    }

    fn is_operator(&self) -> bool {
        matches!(self, Self::Operator)
    }

    fn trace(&self) -> Option<Value> {
        match self {
            Self::Operator => None,
            Self::AgentRun {
                run_id,
                tool_call_id,
                project_id,
                ..
            } => {
                Some(json!({"runId": run_id, "toolCallId": tool_call_id, "projectId": project_id}))
            }
        }
    }
}

/// Backends whose confinement has been qualified in this runtime.
#[derive(Debug, Clone, Default)]
pub struct Backends {
    available: BTreeSet<String>,
}

impl Backends {
    /// No process or script backend has passed its qualification gate.
    pub fn unqualified() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn with_available(names: &[&str]) -> Self {
        Self {
            available: names.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn is_available(&self, name: &str) -> bool {
        self.available.contains(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Reserved,
    BackendUnavailable,
}

impl Availability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Reserved => "reserved",
            Self::BackendUnavailable => "backend_unavailable",
        }
    }

    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Reserved => Some("command_unavailable"),
            Self::BackendUnavailable => Some("sandbox_unavailable"),
        }
    }
}

pub struct Invocation<'a> {
    pub caller: &'a Caller,
    pub registry: &'a Registry,
    pub runtime: &'a RuntimeFacts,
}

#[async_trait]
pub trait CommandHandler: Send + Sync {
    fn command_id(&self) -> &'static str;
    fn contract_version(&self) -> u32;
    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError>;
}

/// Compiled contracts paired with their handlers.
pub struct Registry {
    catalog: Arc<Catalog>,
    handlers: HashMap<String, Arc<dyn CommandHandler>>,
    backends: Backends,
}

impl Registry {
    pub fn build(
        catalog: Arc<Catalog>,
        handlers: Vec<Arc<dyn CommandHandler>>,
        backends: Backends,
    ) -> Result<Self, String> {
        let mut by_id: HashMap<String, Arc<dyn CommandHandler>> = HashMap::new();
        for handler in handlers {
            let id = handler.command_id();
            let contract = catalog
                .command(id)
                .ok_or_else(|| format!("handler {id} has no contract"))?;
            if contract.contract_version != handler.contract_version() {
                return Err(format!(
                    "handler {id} implements v{} but the contract is v{}",
                    handler.contract_version(),
                    contract.contract_version
                ));
            }
            if contract.declared == Declared::Reserved {
                return Err(format!("reserved command {id} cannot have a handler"));
            }
            if by_id.insert(id.to_owned(), handler).is_some() {
                return Err(format!("duplicate handler for {id}"));
            }
        }
        let registry = Self {
            catalog,
            handlers: by_id,
            backends,
        };
        for contract in &registry.catalog.commands {
            let executable = contract.declared == Declared::Delivered
                && contract
                    .backend
                    .as_deref()
                    .is_none_or(|backend| registry.backends.is_available(backend));
            if executable && !registry.handlers.contains_key(&contract.id) {
                return Err(format!(
                    "executable contract {} has no handler",
                    contract.id
                ));
            }
        }
        Ok(registry)
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn availability(&self, contract: &CommandContract) -> Availability {
        if contract.declared == Declared::Reserved {
            return Availability::Reserved;
        }
        match contract.backend.as_deref() {
            Some(backend) if !self.backends.is_available(backend) => {
                Availability::BackendUnavailable
            }
            _ => Availability::Available,
        }
    }

    pub fn visible<'a>(&'a self, caller: &Caller) -> impl Iterator<Item = &'a CommandContract> {
        let caller = caller.clone();
        self.catalog
            .commands
            .iter()
            .filter(move |contract| caller.sees(contract))
    }

    fn visible_command(&self, caller: &Caller, id: &str) -> Option<&CommandContract> {
        self.catalog
            .command(id)
            .filter(|contract| caller.sees(contract))
    }

    /// Named backends and whether each can run commands now.
    pub fn backend_report(&self) -> Vec<Value> {
        let names: BTreeSet<&str> = self
            .catalog
            .commands
            .iter()
            .filter_map(|contract| contract.backend.as_deref())
            .collect();
        std::iter::once(json!({"name": "command_registry", "available": true, "reason": null}))
            .chain(names.into_iter().map(|name| {
                let available = self.backends.is_available(name);
                json!({
                    "name": name,
                    "available": available,
                    "reason": (!available).then_some("sandbox_unavailable"),
                })
            }))
            .collect()
    }
}

/// Runtime facts the system commands report.
pub struct RuntimeFacts {
    pub started_at: String,
    pub listen: String,
    pub hmac_auth: bool,
    pub kill_switch: Arc<rushdino_agent::safety::KillSwitch>,
}

pub struct CommandService {
    registry: Registry,
    runtime: RuntimeFacts,
    pool: Arc<sqlx::SqlitePool>,
}

impl CommandService {
    pub fn new(
        runtime: RuntimeFacts,
        pool: Arc<sqlx::SqlitePool>,
    ) -> rushdino_common::Result<Self> {
        let handlers: Vec<Arc<dyn CommandHandler>> = vec![
            Arc::new(catalog_commands::List),
            Arc::new(catalog_commands::Describe),
            Arc::new(system_commands::Health),
            Arc::new(system_commands::Status),
        ];
        let registry = Registry::build(
            Arc::new(Catalog::compiled().clone()),
            handlers,
            Backends::unqualified(),
        )
        .map_err(rushdino_common::AppError::Agent)?;
        Ok(Self {
            registry,
            runtime,
            pool,
        })
    }

    /// The agent principal, attributed to its conversation's persisted project.
    pub async fn agent_caller(
        &self,
        context: rushdino_agent::CommandCallContext,
    ) -> rushdino_common::Result<Caller> {
        let project_id = match &context.conversation_id {
            Some(conversation) => {
                sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
                    .bind(conversation)
                    .fetch_optional(self.pool.as_ref())
                    .await?
                    .flatten()
            }
            None => None,
        };
        Ok(Caller::AgentRun {
            run_id: context.run_id,
            tool_call_id: context.tool_call_id,
            delegated: context.delegated,
            project_id,
        })
    }

    /// Admit one request for `caller`; every failure is an envelope.
    pub async fn invoke(&self, caller: &Caller, request: Value) -> CommandResult {
        let command_id = request["commandId"].as_str().map(str::to_owned);
        let version = request["contractVersion"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok());
        let request_id = request["requestId"].as_str().map(str::to_owned);
        let parsed: CommandRequest = match serde_json::from_value(request) {
            Ok(parsed) => parsed,
            Err(error) => {
                return CommandResult::failed(
                    command_id,
                    version,
                    request_id,
                    CommandError::invalid(format!("invalid request envelope: {error}")),
                )
            }
        };
        let mut result = match self.admit(caller, &parsed).await {
            Ok(data) => CommandResult::succeeded(&parsed, data),
            Err(error) => CommandResult::failed(
                Some(parsed.command_id.clone()),
                Some(parsed.contract_version),
                Some(parsed.request_id.clone()),
                error,
            ),
        };
        result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
        result.trace = caller.trace();
        result
    }

    async fn admit(
        &self,
        caller: &Caller,
        request: &CommandRequest,
    ) -> Result<Value, CommandError> {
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
        if let Some(task_id) = &request.task_id {
            return Err(CommandError::new(
                ErrorCode::TaskNotFound,
                "no task with this id is visible to the caller",
            )
            .with_details(json!({"taskId": task_id})));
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
        let contract = self
            .registry
            .visible_command(caller, &request.command_id)
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::UnknownCommand,
                    format!("unknown command {}", request.command_id),
                )
            })?;
        if contract.contract_version != request.contract_version {
            return Err(unsupported_version(contract, request.contract_version));
        }
        match self.registry.availability(contract) {
            Availability::Available => {}
            Availability::Reserved => {
                return Err(CommandError::new(
                    ErrorCode::CommandUnavailable,
                    format!("{} is reserved and not executable", contract.id),
                ))
            }
            Availability::BackendUnavailable => {
                return Err(CommandError::new(
                    ErrorCode::SandboxUnavailable,
                    format!(
                        "{} needs a confinement backend that is not qualified",
                        contract.id
                    ),
                )
                .with_details(json!({"backend": contract.backend})))
            }
        }
        let handler = self.registry.handlers.get(&contract.id).ok_or_else(|| {
            CommandError::new(ErrorCode::ExecutionFailed, "command handler is missing")
        })?;
        let call = Invocation {
            caller,
            registry: &self.registry,
            runtime: &self.runtime,
        };
        handler.run(&call, request.arguments.clone()).await
    }
}

fn unsupported_version(contract: &CommandContract, requested: u32) -> CommandError {
    CommandError::new(
        ErrorCode::UnsupportedContractVersion,
        format!(
            "{} v{requested} is not supported; this runtime serves v{}",
            contract.id, contract.contract_version
        ),
    )
    .with_details(json!({"supported": [contract.contract_version]}))
}

/// Closed arguments: unknown fields and wrong types are invalid input.
fn parse_arguments<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T, CommandError> {
    serde_json::from_value(arguments)
        .map_err(|error| CommandError::invalid(format!("invalid arguments: {error}")))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
