//! Board rights of a bot: it sees and edits its own board and the boards of bots below it; Main
//! (and the operator) see and edit all. Messaging any bot stays open to everyone.

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{
    agent_manager::MAIN_BOT_ID, bot_tasks::BotTask, team_hierarchy::Org,
    team_ops::normalize_agent_name,
};

pub(crate) struct Access<'a> {
    pub actor: &'a str,
    pub org: &'a Org,
}

impl Access<'_> {
    pub fn is_root(&self) -> bool {
        self.actor == MAIN_BOT_ID || self.actor == crate::team_hierarchy::OPERATOR
    }

    fn owns_branch_of(&self, bot: &str) -> bool {
        bot == self.actor || self.org.manages(self.actor, bot)
    }

    pub fn can_see(&self, task: &BotTask) -> bool {
        if self.is_root() || task.created_by == self.actor {
            return true;
        }
        task.assigned_agent
            .as_deref()
            .is_some_and(|bot| self.owns_branch_of(bot))
    }

    pub fn check_edit(&self, task: &BotTask) -> Result<()> {
        if self.can_see(task) {
            return Ok(());
        }
        let holder = task.assigned_agent.as_deref().unwrap_or("another bot");
        Err(forbidden(&format!(
            "task {} is on {holder}'s board, outside your branch; message {holder} or use `request_work`",
            task.id
        )))
    }

    pub fn check_delete(&self, task: &BotTask) -> Result<()> {
        let manages_holder = task
            .assigned_agent
            .as_deref()
            .is_some_and(|bot| self.org.manages(self.actor, bot));
        if self.is_root() || task.created_by == self.actor || manages_holder {
            return Ok(());
        }
        Err(forbidden(&format!(
            "only whoever created task {} or a bot above its holder may delete it",
            task.id
        )))
    }

    /// Unassigned new work lands on the caller's own board unless Main creates it.
    pub fn default_assignee(&self, raw: Option<&str>) -> Option<String> {
        raw.map(normalize_agent_name)
            .filter(|s| !s.is_empty())
            .or_else(|| (!self.is_root()).then(|| self.actor.to_owned()))
    }

    pub fn check_assign(&self, bot: Option<&str>) -> Result<()> {
        match bot {
            None => Ok(()),
            Some(_) if self.is_root() => Ok(()),
            Some(bot) if self.owns_branch_of(bot) => Ok(()),
            Some(bot) => Err(forbidden(&format!(
                "{bot} is not below you; use `request_work` so {}'s manager decides",
                bot
            ))),
        }
    }

    /// Only the bot itself or a bot above it may pause its auto-pull.
    pub fn check_pause_autopull(&self, bot: &str) -> Result<()> {
        if bot != self.actor && !self.org.manages(self.actor, bot) {
            return Err(forbidden(&format!(
                "only {bot} or a bot above it may pause its auto-pull"
            )));
        }
        Ok(())
    }
}

fn forbidden(message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "outside_your_branch",
        message: message.to_owned(),
    }
}
