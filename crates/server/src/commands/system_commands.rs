use async_trait::async_trait;
use rushdino_common::commands::{CommandError, PROTOCOL_VERSION};
use serde_json::{json, Value};

use super::{Caller, CommandHandler, Invocation};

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

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        if arguments.as_object().is_none_or(|a| !a.is_empty()) {
            return Err(CommandError::invalid("system.health takes no arguments"));
        }
        Ok(json!({
            "status": "ok",
            "startedAt": call.runtime.started_at,
            "backends": call.registry.backend_report(),
        }))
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

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        if arguments.as_object().is_none_or(|a| !a.is_empty()) {
            return Err(CommandError::invalid("system.status takes no arguments"));
        }
        let catalog = call.registry.catalog();
        let mut status = json!({
            "mode": "foreground",
            "protocolVersion": PROTOCOL_VERSION,
            "catalogVersion": catalog.catalog_version,
            "catalogHash": catalog.hash(),
            "backends": call.registry.backend_report(),
            "tasks": call.task.map_or_else(Vec::new, |task| vec![json!({"taskId": task.task_id})]),
        });
        if let Some(task) = call.task {
            status["project"] = json!({"id": task.project_id});
        } else if let Caller::AgentRun { project_id, .. } = call.caller {
            status["project"] = json!(project_id.as_ref().map(|id| json!({"id": id})));
        }
        if call.is_administrator() {
            status["administration"] = json!({
                "listen": call.runtime.listen,
                "hmacAuth": call.runtime.hmac_auth,
                "killSwitchEngaged": call.runtime.kill_switch.engaged(),
            });
        }
        Ok(status)
    }
}
