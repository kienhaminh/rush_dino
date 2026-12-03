use async_trait::async_trait;
use rushdino_common::commands::{CommandError, CommandRequest, PROTOCOL_VERSION};
use serde_json::json;

use super::{
    registry::{parse_empty_arguments, CommandOutcome},
    CommandHandler, Invocation,
};

pub(super) struct Health;
pub(super) struct Status;

#[async_trait]
impl CommandHandler for Health {
    fn command_id(&self) -> &'static str {
        "system.health"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn execute(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        parse_empty_arguments(&request.arguments, self.command_id())?;
        Ok(CommandOutcome::Inline(json!({
            "status": "ok",
            "startedAt": call.runtime.started_at,
        })))
    }
}

#[async_trait]
impl CommandHandler for Status {
    fn command_id(&self) -> &'static str {
        "system.status"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn execute(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandOutcome, CommandError> {
        parse_empty_arguments(&request.arguments, self.command_id())?;
        let catalog = call.registry.catalog();
        Ok(CommandOutcome::Inline(json!({
            "mode": "foreground",
            "protocolVersion": PROTOCOL_VERSION,
            "catalogVersion": catalog.catalog_version,
            "catalogHash": catalog.hash(),
            "administration": {
                "listen": call.runtime.listen,
                "hmacAuth": true,
            },
        })))
    }
}
