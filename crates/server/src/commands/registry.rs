//! Command handlers, the invocation they run with, and the registry pairing them with contracts.
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

use async_trait::async_trait;
use rushdino_common::commands::{
    Catalog, CommandContract, CommandError, CommandRequest, CommandResult, Declared, ErrorCode,
};
use serde_json::{json, Value};

use super::{process, ArtifactStore, Caller, RuntimeFacts, TaskBinding, TaskStore};

/// Backends whose confinement has been qualified in this runtime.
#[derive(Debug, Clone, Default)]
pub struct Backends {
    available: BTreeSet<String>,
}

impl Backends {
    /// Only backends that passed their qualification gate on this host. The
    /// script worker runs inside the verified Supervisor helper.
    pub fn qualified(process: &process::Backend) -> Self {
        Self {
            available: if process.available() {
                ["process_supervisor", "script_worker"]
                    .map(str::to_owned)
                    .into()
            } else {
                BTreeSet::new()
            },
        }
    }

    #[cfg(test)]
    pub fn unqualified() -> Self {
        Self::default()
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

#[derive(Clone, Copy)]
pub struct Invocation<'a> {
    pub(crate) service: &'a super::CommandService,
    pub(crate) wait_execution: crate::run_operations::WaitExecution,
    pub caller: &'a Caller,
    pub request_id: &'a str,
    pub task: Option<&'a TaskBinding>,
    pub registry: &'a Registry,
    pub runtime: &'a RuntimeFacts,
    pub tasks: &'a TaskStore,
    pub artifacts: &'a ArtifactStore,
    pub processes: &'a Arc<process::ProcessService>,
    /// The recorded invocation, once a task admitted it.
    pub invocation_id: Option<&'a str>,
    /// The request ID and payload digest a task admitted.
    pub request: Option<(&'a str, &'a str)>,
}

impl Invocation<'_> {
    pub(super) fn sees(&self, contract: &CommandContract) -> bool {
        self.caller.sees(contract, self.task)
    }

    /// The operator acting outside any task.
    pub(crate) fn is_administrator(&self) -> bool {
        matches!(self.caller, Caller::Operator) && self.task.is_none()
    }

    pub(super) fn trace(&self) -> Option<Value> {
        let mut trace = match self.caller {
            Caller::AgentRun {
                run_id,
                tool_call_id,
                project_id,
                ..
            } => json!({"runId": run_id, "toolCallId": tool_call_id, "projectId": project_id}),
            _ if self.task.is_none() => return None,
            _ => json!({}),
        };
        if let Some(task) = self.task {
            trace["taskId"] = json!(task.task_id);
            trace["projectId"] = json!(task.project_id);
        }
        trace["principal"] = json!(self.caller.label());
        Some(trace)
    }
}

#[async_trait]
pub trait CommandHandler: Send + Sync {
    fn command_id(&self) -> &'static str;
    fn contract_version(&self) -> u32;
    async fn run(&self, _call: &Invocation<'_>, _arguments: Value) -> Result<Value, CommandError> {
        Err(CommandError::new(
            ErrorCode::CommandUnavailable,
            "this handler returns an owner result",
        ))
    }

    /// Owners with durable admission return their status and replay metadata
    /// without placing private control fields inside user data.
    async fn invoke(&self, call: &Invocation<'_>, request: &CommandRequest) -> CommandResult {
        match self.run(call, request.arguments.clone()).await {
            Ok(data) => {
                let contract = call
                    .registry
                    .catalog()
                    .command(&request.command_id)
                    .expect("registered contract");
                super::pipeline::bounded(call, contract, self, request, data).await
            }
            Err(error) => CommandResult::failed(
                Some(request.command_id.clone()),
                Some(request.contract_version),
                Some(request.request_id.clone()),
                error,
            ),
        }
    }

    /// Artifact references the result lists for `data`.
    fn artifacts(&self, _data: &Value) -> Vec<Value> {
        Vec::new()
    }

    /// The execution a result starts; such results are `accepted`.
    fn execution_id(&self, _data: &Value) -> Option<String> {
        None
    }

    /// Whether a mutation spends one of the task's admissions. Stopping
    /// work never does.
    fn needs_admission(&self) -> bool {
        true
    }

    /// Whether `data` is a recorded result returned again.
    fn replayed(&self, _data: &Value) -> bool {
        false
    }
}

/// Compiled contracts paired with their handlers.
pub struct Registry {
    catalog: Arc<Catalog>,
    pub(super) handlers: HashMap<String, Arc<dyn CommandHandler>>,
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

    pub fn visible<'a>(
        &'a self,
        call: &'a Invocation<'_>,
    ) -> impl Iterator<Item = &'a CommandContract> + 'a {
        self.catalog
            .commands
            .iter()
            .filter(move |contract| call.sees(contract))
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

/// Closed arguments: unknown fields and wrong types are invalid input.
pub(super) fn parse_arguments<T: serde::de::DeserializeOwned>(
    arguments: Value,
) -> Result<T, CommandError> {
    serde_json::from_value(arguments)
        .map_err(|error| CommandError::invalid(format!("invalid arguments: {error}")))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
