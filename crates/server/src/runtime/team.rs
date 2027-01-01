//! Server bridge implementing `rushdino_agent::team::TeamRuntime` over `BotStore`.
use async_trait::async_trait;
use rushdino_agent::team::{
    BotInfo, BotPermission, BotUpdate as AgentBotUpdate, NewBot, TeamRuntime,
};
use rushdino_common::Result;

use crate::{state::AppState, store::BotUpdate};

/// Dispatches `team(list | create | update | delete)` calls against [`AppState`].
pub struct TeamBridge {
    state: AppState,
}

impl TeamBridge {
    pub fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[async_trait]
impl TeamRuntime for TeamBridge {
    async fn list_bots(&self) -> Result<Vec<BotInfo>> {
        let bots = self.state.bots.list().await?;
        Ok(bots
            .into_iter()
            .map(|b| BotInfo {
                is_default: b.is_default(),
                id: b.id,
                name: b.name,
                instructions: b.instructions,
                permissions: b.permissions,
            })
            .collect())
    }

    async fn bot_permissions(&self, bot_id: &str) -> Result<Vec<BotPermission>> {
        let bot = self.state.bots.get(bot_id).await?;
        Ok(bot.permissions)
    }

    async fn create_bot(&self, bot: NewBot) -> Result<BotInfo> {
        let id_source = bot.id.as_deref().unwrap_or(&bot.name);
        let mut created = self
            .state
            .bots
            .create(id_source, &bot.name, &bot.instructions, &bot.permissions)
            .await?;
        if bot.model.is_some() || bot.effort.is_some() {
            created = self
                .state
                .bots
                .update(
                    &created.id,
                    BotUpdate {
                        model: bot.model.as_deref().map(Some),
                        effort: bot.effort.as_deref().map(Some),
                        ..BotUpdate::default()
                    },
                )
                .await?;
        }
        let conv_id = format!("bot:{}", created.id);
        self.state
            .store
            .ensure_bot_session(&conv_id, &created.id, &created.name)
            .await?;
        self.state.task_dispatcher.bump_roster();
        Ok(BotInfo {
            is_default: created.is_default(),
            id: created.id,
            name: created.name,
            instructions: created.instructions,
            permissions: created.permissions,
        })
    }

    async fn update_bot(&self, update: AgentBotUpdate) -> Result<BotInfo> {
        let updated = self
            .state
            .bots
            .update(
                &update.id,
                BotUpdate {
                    name: update.name.as_deref(),
                    instructions: update.instructions.as_deref(),
                    model: update.model.as_ref().map(|m| m.as_deref()),
                    effort: update.effort.as_ref().map(|e| e.as_deref()),
                    permissions: update.permissions.as_deref(),
                    ..BotUpdate::default()
                },
            )
            .await?;
        self.state.task_dispatcher.bump_roster();
        Ok(BotInfo {
            is_default: updated.is_default(),
            id: updated.id,
            name: updated.name,
            instructions: updated.instructions,
            permissions: updated.permissions,
        })
    }

    async fn delete_bot(&self, bot_id: &str) -> Result<()> {
        self.state.bots.delete(bot_id).await?;
        self.state.task_dispatcher.bump_roster();
        Ok(())
    }
}
