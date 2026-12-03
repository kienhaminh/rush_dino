use async_trait::async_trait;
use rushdino_common::commands::{
    canonical_json, CommandContract, CommandError, CommandRequest, ErrorCode,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    parse_arguments, registry::CommandOutcome, unsupported_version, Availability, CommandHandler,
    Invocation,
};

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 50;

pub(super) struct List;
pub(super) struct Describe;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListArguments {
    scope: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
    available_only: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DescribeArguments {
    command_id: Option<String>,
    scope: Option<String>,
    contract_version: Option<u32>,
}

fn unknown_scope(scope: &str) -> CommandError {
    CommandError::new(ErrorCode::UnknownScope, format!("unknown scope {scope}"))
}

fn summary(call: &Invocation<'_>, contract: &CommandContract) -> Value {
    let availability = call.registry.availability(contract);
    json!({
        "id": contract.id,
        "contractVersion": contract.contract_version,
        "purpose": contract.purpose,
        "effects": contract.effects,
        "availability": availability.label(),
        "unavailableReason": availability.reason(),
    })
}

#[async_trait]
impl CommandHandler for List {
    fn command_id(&self) -> &'static str {
        "catalog.list"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn execute(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        let arguments: ListArguments = parse_arguments(request.arguments.clone())?;
        let limit = arguments.limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(CommandError::invalid(format!(
                "limit must be 1-{MAX_LIMIT}"
            )));
        }
        let available_only = arguments.available_only.unwrap_or(true);
        let catalog = call.registry.catalog();
        let (kind, mut items) = match &arguments.scope {
            None => {
                let items = catalog
                    .scopes
                    .iter()
                    .map(|scope| {
                        let commands: Vec<&CommandContract> = catalog
                            .commands
                            .iter()
                            .filter(|c| c.scope == scope.id)
                            .collect();
                        let available = commands
                            .iter()
                            .any(|c| call.registry.availability(c) == Availability::Available);
                        json!({
                            "id": scope.id,
                            "purpose": scope.purpose,
                            "resourceBoundary": scope.resource_boundary,
                            "delivery": scope.delivery,
                            "availability": if available { "available" } else { "unavailable" },
                            "commandCount": commands.len(),
                        })
                    })
                    .collect::<Vec<_>>();
                ("scopes", items)
            }
            Some(scope) => {
                catalog.scope(scope).ok_or_else(|| unknown_scope(scope))?;
                let items = catalog
                    .commands
                    .iter()
                    .filter(|contract| &contract.scope == scope)
                    .map(|contract| summary(call, contract))
                    .collect::<Vec<_>>();
                ("commands", items)
            }
        };
        if available_only {
            items.retain(|item| item["availability"] == "available");
        }
        let view = json!({
            "catalogHash": catalog.hash(),
            "kind": kind,
            "scope": arguments.scope,
            "availableOnly": available_only,
            "items": items,
        });
        let view_hash = format!(
            "sha256:{}",
            rushdino_common::digest::sha256_hex(canonical_json(&view))
        );
        let tag = &view_hash[7..23];
        let offset = match &arguments.cursor {
            None => 0,
            Some(cursor) => {
                let (offset, cursor_tag) = cursor
                    .split_once('.')
                    .and_then(|(offset, tag)| Some((offset.parse::<usize>().ok()?, tag)))
                    .ok_or_else(|| CommandError::invalid("malformed cursor"))?;
                if cursor_tag != tag || offset > items.len() {
                    return Err(CommandError::new(
                        ErrorCode::CursorExpired,
                        "the cursor belongs to another catalog view; restart from the first page",
                    ));
                }
                offset
            }
        };
        let end = (offset + limit as usize).min(items.len());
        let next_cursor = (end < items.len()).then(|| format!("{end}.{tag}"));
        Ok(CommandOutcome::Inline(json!({
            "catalogVersion": catalog.catalog_version,
            "catalogHash": catalog.hash(),
            "viewHash": view_hash,
            "kind": kind,
            "items": &items[offset..end],
            "nextCursor": next_cursor,
        })))
    }
}

#[async_trait]
impl CommandHandler for Describe {
    fn command_id(&self) -> &'static str {
        "catalog.describe"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn execute(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        let arguments: DescribeArguments = parse_arguments(request.arguments.clone())?;
        let catalog = call.registry.catalog();
        match (arguments.command_id, arguments.scope) {
            (Some(id), None) => {
                let contract = catalog
                    .commands
                    .iter()
                    .find(|contract| contract.id == id)
                    .ok_or_else(|| {
                        CommandError::new(
                            ErrorCode::UnknownCommand,
                            format!("unknown command {id}"),
                        )
                    })?;
                if let Some(version) = arguments.contract_version {
                    if version != contract.contract_version {
                        return Err(unsupported_version(contract, version));
                    }
                }
                let availability = call.registry.availability(contract);
                let candidate = (availability == Availability::Available).then(|| {
                    json!({
                        "id": contract.id,
                        "contractVersion": contract.contract_version,
                        "description": contract.candidate_description(),
                    })
                });
                Ok(CommandOutcome::Inline(json!({
                    "catalogVersion": catalog.catalog_version,
                    "catalogHash": catalog.hash(),
                    "availability": availability.label(),
                    "unavailableReason": availability.reason(),
                    "contract": contract,
                    "help": contract.help(),
                    "candidate": candidate,
                })))
            }
            (None, Some(scope_id)) => {
                if arguments.contract_version.is_some() {
                    return Err(CommandError::invalid(
                        "contractVersion applies to commandId, not scope",
                    ));
                }
                let scope = catalog
                    .scope(&scope_id)
                    .ok_or_else(|| unknown_scope(&scope_id))?;
                let commands: Vec<&CommandContract> = catalog
                    .commands
                    .iter()
                    .filter(|contract| contract.scope == scope_id)
                    .collect();
                Ok(CommandOutcome::Inline(json!({
                    "catalogVersion": catalog.catalog_version,
                    "catalogHash": catalog.hash(),
                    "scope": scope,
                    "commands": commands.iter().map(|c| summary(call, c)).collect::<Vec<_>>(),
                    "help": scope.help(&commands),
                })))
            }
            _ => Err(CommandError::invalid(
                "give exactly one of commandId or scope",
            )),
        }
    }
}
