use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rushdino_agent::{
    react_loop::ToolExecutor,
    team::{BotInfo, BotPermission, BotUpdate, NewBot, TeamRuntime},
    tool_registry::ToolRegistry,
    tools::TeamTool,
};
use rushdino_common::{AppError, Result, models::ToolCall};
use serde_json::{Value, json};

struct StubRuntime {
    bots: Mutex<Vec<BotInfo>>,
}

#[async_trait]
impl TeamRuntime for StubRuntime {
    async fn list_bots(&self) -> Result<Vec<BotInfo>> {
        Ok(self.bots.lock().unwrap().clone())
    }

    async fn create_bot(&self, bot: NewBot) -> Result<BotInfo> {
        let info = BotInfo {
            id: bot.id.unwrap_or_else(|| bot.name.to_lowercase()),
            name: bot.name,
            instructions: bot.instructions,
            permissions: bot.permissions,
            is_default: false,
        };
        self.bots.lock().unwrap().push(info.clone());
        Ok(info)
    }

    async fn update_bot(&self, update: BotUpdate) -> Result<BotInfo> {
        let mut guard = self.bots.lock().unwrap();
        let entry = guard
            .iter_mut()
            .find(|b| b.id == update.id)
            .ok_or_else(|| AppError::NotFound(format!("bot '{}'", update.id)))?;
        if let Some(name) = update.name {
            entry.name = name;
        }
        if let Some(instructions) = update.instructions {
            entry.instructions = instructions;
        }
        if let Some(perms) = update.permissions {
            entry.permissions = perms;
        }
        Ok(entry.clone())
    }

    async fn delete_bot(&self, bot_id: &str) -> Result<()> {
        let mut guard = self.bots.lock().unwrap();
        let before = guard.len();
        guard.retain(|b| b.id != bot_id);
        if guard.len() == before {
            return Err(AppError::NotFound(format!("bot '{bot_id}'")));
        }
        Ok(())
    }
}

fn call(args: Value) -> ToolCall {
    ToolCall {
        id: "tc1".into(),
        name: "team".into(),
        arguments: args,
    }
}

#[tokio::test]
async fn team_tool_lists_peers_enforces_permissions_and_prevents_escalation() {
    let runtime = Arc::new(StubRuntime {
        bots: Mutex::new(vec![
            BotInfo {
                id: "main".into(),
                name: "Dino".into(),
                instructions: String::new(),
                permissions: BotPermission::all(),
                is_default: true,
            },
            BotInfo {
                id: "pm".into(),
                name: "PM".into(),
                instructions: "Coordinates team".into(),
                permissions: vec![
                    BotPermission::BotsCreate,
                    BotPermission::BotsUpdate,
                    BotPermission::BotsGrant,
                    BotPermission::TasksCreate,
                ],
                is_default: false,
            },
            BotInfo {
                id: "coder".into(),
                name: "Coder".into(),
                instructions: "Writes Rust".into(),
                permissions: vec![],
                is_default: false,
            },
        ]),
    });

    // Any peer can list teammates and see permissions.
    let mut coder_reg = ToolRegistry::new();
    coder_reg.register(Arc::new(TeamTool::new(runtime.clone(), "coder")));
    let list_out = coder_reg.execute(&call(json!({ "action": "list" }))).await;
    assert!(!list_out.is_error);
    assert!(list_out.content.contains("pm"));
    assert!(list_out.content.contains("bots:create"));

    // Coder lacks bots:create.
    let denied = coder_reg
        .execute(&call(json!({
            "action": "create",
            "id": "helper",
            "name": "Helper",
            "instructions": "Assists"
        })))
        .await;
    assert!(denied.is_error);
    assert!(denied.content.contains("bots:create"));

    // PM has bots:create + bots:grant + tasks:create -> can grant tasks:create to QA.
    let mut pm_reg = ToolRegistry::new();
    pm_reg.register(Arc::new(TeamTool::new(runtime.clone(), "pm")));
    let ok = pm_reg
        .execute(&call(json!({
            "action": "create",
            "id": "qa",
            "name": "QA",
            "instructions": "Tests releases",
            "permissions": ["tasks:create"]
        })))
        .await;
    assert!(!ok.is_error, "{}", ok.content);

    // PM lacks bots:delete -> cannot grant bots:delete (anti-escalation) and cannot delete bots.
    let escalate = pm_reg
        .execute(&call(json!({
            "action": "update",
            "id": "qa",
            "permissions": ["bots:delete"]
        })))
        .await;
    assert!(escalate.is_error);
    assert!(escalate.content.contains("bots:delete"));

    let del_denied = pm_reg
        .execute(&call(json!({
            "action": "delete",
            "id": "qa"
        })))
        .await;
    assert!(del_denied.is_error);
    assert!(del_denied.content.contains("bots:delete"));

    // Main has bots:delete -> can delete qa, but cannot delete main.
    let mut main_reg = ToolRegistry::new();
    main_reg.register(Arc::new(TeamTool::new(runtime.clone(), "main")));
    assert!(
        main_reg
            .execute(&call(json!({ "action": "delete", "id": "main" })))
            .await
            .is_error
    );
    let del_ok = main_reg
        .execute(&call(json!({ "action": "delete", "id": "qa" })))
        .await;
    assert!(!del_ok.is_error, "{}", del_ok.content);
}
