//! Unified `team` tool (`action: list | create | update | delete`) for peer roster and
//! permission management.
use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    react_loop::ToolOutput,
    team::{BotPermission, BotUpdate, NewBot, TeamRuntime},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum TeamAction {
    List,
    Create,
    Update,
    Delete,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamArgs {
    action: TeamAction,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    instructions: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    permissions: Option<Vec<BotPermission>>,
}

/// Gives bots permission-checked access to discover peers (`list`) and create, update, grant
/// permissions on, or delete peer bots.
#[derive(Clone)]
pub struct TeamTool {
    runtime: Arc<dyn TeamRuntime>,
    caller_bot_id: String,
}

impl TeamTool {
    pub fn new(runtime: Arc<dyn TeamRuntime>, caller_bot_id: impl Into<String>) -> Self {
        Self {
            runtime,
            caller_bot_id: caller_bot_id.into(),
        }
    }

    async fn handle_list(&self) -> ToolOutput {
        match self.runtime.list_bots().await {
            Ok(bots) if bots.is_empty() => ToolOutput::ok("No bots configured."),
            Ok(bots) => {
                let lines: Vec<String> = bots
                    .into_iter()
                    .map(|b| {
                        let role = if b.is_default { " (default)" } else { "" };
                        let perms = if b.permissions.is_empty() {
                            String::new()
                        } else {
                            let list: Vec<&str> =
                                b.permissions.iter().map(|p| p.as_str()).collect();
                            format!(" [{}]", list.join(", "))
                        };
                        let note = b.instructions.trim();
                        if note.is_empty() {
                            format!("- {} — {}{role}{perms}", b.id, b.name)
                        } else {
                            format!("- {} — {}{role}{perms}: {note}", b.id, b.name)
                        }
                    })
                    .collect();
                ToolOutput::ok(lines.join("\n"))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_create(&self, args: TeamArgs) -> ToolOutput {
        let caller_perms = match self.runtime.bot_permissions(&self.caller_bot_id).await {
            Ok(p) => p,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        if !caller_perms.contains(&BotPermission::BotsCreate) {
            return ToolOutput::err(format!(
                "permission denied: bot '{}' lacks 'bots:create'",
                self.caller_bot_id
            ));
        }
        let Some(name) = args
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("missing required field 'name' for create");
        };
        let permissions = args.permissions.unwrap_or_default();
        if !permissions.is_empty()
            && let Err(e) = BotPermission::validate_grant(&caller_perms, &permissions)
        {
            return ToolOutput::err(e.to_string());
        }
        match self
            .runtime
            .create_bot(NewBot {
                id: args
                    .id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                name: name.to_owned(),
                instructions: args.instructions.unwrap_or_default(),
                model: args
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                effort: args
                    .effort
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                permissions,
            })
            .await
        {
            Ok(bot) => ToolOutput::ok(format!("Created bot '{}' ({}).", bot.id, bot.name)),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_update(&self, args: TeamArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for update");
        };
        let caller_perms = match self.runtime.bot_permissions(&self.caller_bot_id).await {
            Ok(p) => p,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let edits_profile = args.name.is_some()
            || args.instructions.is_some()
            || args.model.is_some()
            || args.effort.is_some();
        if edits_profile && !caller_perms.contains(&BotPermission::BotsUpdate) {
            return ToolOutput::err(format!(
                "permission denied: bot '{}' lacks 'bots:update'",
                self.caller_bot_id
            ));
        }
        if let Some(perms) = &args.permissions
            && let Err(e) = BotPermission::validate_grant(&caller_perms, perms)
        {
            return ToolOutput::err(e.to_string());
        }
        if !edits_profile && args.permissions.is_none() {
            return ToolOutput::err("no fields provided to update");
        }
        match self
            .runtime
            .update_bot(BotUpdate {
                id: id.to_owned(),
                name: args.name,
                instructions: args.instructions,
                model: args.model.map(|m| {
                    let trimmed = m.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                }),
                effort: args.effort.map(|e| {
                    let trimmed = e.trim().to_owned();
                    (!trimmed.is_empty()).then_some(trimmed)
                }),
                permissions: args.permissions,
            })
            .await
        {
            Ok(bot) => ToolOutput::ok(format!("Updated bot '{}' ({}).", bot.id, bot.name)),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_delete(&self, args: TeamArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for delete");
        };
        let caller_perms = match self.runtime.bot_permissions(&self.caller_bot_id).await {
            Ok(p) => p,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        if !caller_perms.contains(&BotPermission::BotsDelete) {
            return ToolOutput::err(format!(
                "permission denied: bot '{}' lacks 'bots:delete'",
                self.caller_bot_id
            ));
        }
        if id == rushdino_common::constants::MAIN_BOT_ID {
            return ToolOutput::err("cannot delete the default 'main' bot");
        }
        if id == self.caller_bot_id {
            return ToolOutput::err("cannot delete yourself");
        }
        match self.runtime.delete_bot(id).await {
            Ok(()) => ToolOutput::ok(format!("Deleted bot '{id}'.")),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }
}

#[async_trait]
impl Tool for TeamTool {
    fn name(&self) -> &str {
        "team"
    }

    fn description(&self) -> &str {
        "Discover peer bots ('list') and create, update, grant permissions on, or delete peer bots when permitted."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "create", "update", "delete"],
                    "description": "'list' shows peers and their permissions; 'create'/'update'/'delete' manage peers (requires matching bots:* permission)."
                },
                "id": {
                    "type": "string",
                    "description": "Bot id (optional slug for 'create'; required for 'update' and 'delete')."
                },
                "name": {
                    "type": "string",
                    "description": "Display name (required for 'create'; optional for 'update')."
                },
                "instructions": {
                    "type": "string",
                    "description": "Role, specialty, and guidelines for the bot."
                },
                "model": {
                    "type": "string",
                    "description": "Optional model override."
                },
                "effort": {
                    "type": "string",
                    "description": "Optional reasoning effort ('off', 'low', 'medium', 'high')."
                },
                "permissions": {
                    "type": "array",
                    "items": {
                        "type": "string",
                        "enum": ["bots:create", "bots:update", "bots:delete", "bots:grant", "tasks:create", "tasks:assign", "tasks:cancel"]
                    },
                    "description": "Permissions granted to the bot (requires 'bots:grant' and caller must hold each requested permission)."
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: TeamArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match parsed.action {
            TeamAction::List => self.handle_list().await,
            TeamAction::Create => self.handle_create(parsed).await,
            TeamAction::Update => self.handle_update(parsed).await,
            TeamAction::Delete => self.handle_delete(parsed).await,
        }
    }
}
