//! Command handlers, the invocation they run with, and the registry pairing them with contracts.
use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use rushdino_common::commands::{
    Catalog, CommandContract, CommandError, CommandRequest, CommandResult, Declared, ErrorCode,
};
use serde_json::Value;

use super::{Caller, RuntimeFacts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Reserved,
}

impl Availability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Reserved => "reserved",
        }
    }

    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Reserved => Some("command_unavailable"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Invocation<'a> {
    pub(crate) service: &'a super::CommandService,
    pub(crate) wait_execution: crate::run_operations::WaitExecution,
    pub caller: &'a Caller,
    pub request_id: &'a str,
    pub registry: &'a Registry,
    pub runtime: &'a RuntimeFacts,
}

impl Invocation<'_> {
    pub(super) fn sees(&self, contract: &CommandContract) -> bool {
        self.caller.sees(contract)
    }

    /// The operator.
    pub(crate) fn is_administrator(&self) -> bool {
        matches!(self.caller, Caller::Operator)
    }

    pub(super) fn trace(&self) -> Option<Value> {
        match self.caller {
            Caller::AgentRun {
                run_id,
                tool_call_id,
                ..
            } => Some(serde_json::json!({
                "runId": run_id,
                "toolCallId": tool_call_id,
                "principal": self.caller.label(),
            })),
            Caller::Operator => None,
        }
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

    /// The result of one invocation; owners with their own admission override it.
    async fn invoke(&self, call: &Invocation<'_>, request: &CommandRequest) -> CommandResult {
        match self.run(call, request.arguments.clone()).await {
            Ok(data) => super::pipeline::bounded(request, data),
            Err(error) => CommandResult::failed(
                Some(request.command_id.clone()),
                Some(request.contract_version),
                Some(request.request_id.clone()),
                error,
            ),
        }
    }
}

/// Compiled contracts paired with their handlers.
pub struct Registry {
    catalog: Arc<Catalog>,
    pub(super) handlers: HashMap<String, Arc<dyn CommandHandler>>,
}

impl Registry {
    pub fn build(
        catalog: Arc<Catalog>,
        handlers: Vec<Arc<dyn CommandHandler>>,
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
        };
        for contract in &registry.catalog.commands {
            let executable = contract.declared == Declared::Delivered;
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
        Availability::Available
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
