//! Turn context shared by Main and inbox deliveries. The bot definition is stable;
//! the harness adds only instructions and session data applicable to this request.
use rushdino_common::{
    models::{Message, Role},
    Result,
};
use sqlx::SqlitePool;
use std::path::Path;

use crate::{
    agent_manager::AgentTemplate, pinned_instructions::PinnedInstructions,
    skill_manager::LoadedSkill, system_prompt::runtime_prompt, tool_registry::SessionToolContext,
};

pub fn title_from(input: &str) -> &str {
    if input.len() <= 60 {
        return input;
    }
    &input[..input.floor_char_boundary(60)]
}

pub(crate) enum Audience {
    Outside,
    Team,
    Personal,
}

/// Identifiers come from admission. Main and inbox use different event namespaces.
pub(crate) struct TurnScope<'a> {
    pub event: &'a str,
    pub policy_key: &'a str,
    pub chat: &'a str,
    pub mission: Option<&'a str>,
    pub receipt: Option<&'a str>,
    pub audience: Audience,
}

pub(crate) struct TurnContext<'a> {
    pub bot: &'a AgentTemplate,
    pub tools: &'a SessionToolContext,
    pub scope: TurnScope<'a>,
    pub source: Option<&'a str>,
    pub selected: &'a [LoadedSkill],
    pub project: Option<&'a Path>,
}

impl TurnContext<'_> {
    pub async fn prepare(
        &self,
        pool: &SqlitePool,
        pins: PinnedInstructions,
        history: &mut Vec<Message>,
    ) -> Result<Message> {
        let scope = &self.scope;
        let bot = self.bot.name.as_str();
        let mut text = runtime_prompt(self.bot);
        let mut append = |section: &str| {
            let section = section.trim();
            if !section.is_empty() {
                text.push_str("\n\n");
                text.push_str(section);
            }
        };
        if !matches!(scope.audience, Audience::Outside) {
            for guide in self.tools.active_prompt_guides() {
                append(&guide);
            }
            if let Some(folder) = self.project {
                append(&format!(
                    "Work only in the Space folder: {}",
                    folder.display()
                ));
            }
        }
        let pin_body = match scope.audience {
            Audience::Outside => None,
            Audience::Team => pins.section().await?,
            Audience::Personal => pins.section_for(bot).await?,
        };
        if let Some(body) = pin_body {
            append(&crate::pinned_instructions::titled(&body));
        }
        if self.source == Some("background") {
            append("Complete this UI action and report the result in this separate background session.");
        }
        if let Some(hint) = self
            .source
            .and_then(crate::reply_surface::reply_surface_hint)
        {
            append(hint);
        }
        if let Some(skill) = super::assistant_runs::selected_skills_prompt(self.selected) {
            append(&skill);
        }
        let timing = rushdino_common::timing::Stage::new("context_hub", "prepare");
        let handoff = crate::context_handoff::snapshot_with_receipt(
            pool,
            scope.event,
            bot,
            Some(scope.chat),
            scope.mission,
            scope.receipt,
        )
        .await?;
        if !handoff.is_empty() {
            let mut data =
                Message::new(format!("handoff:{}", scope.policy_key), Role::User, handoff);
            data.is_ephemeral = Some(true);
            history.push(data);
        }
        text.push_str(
            &crate::context_policy::for_turn(
                pool,
                scope.policy_key,
                bot,
                scope.chat,
                scope.mission,
            )
            .await?,
        );
        timing.finish();
        if let (Some(receipt), Some(channel)) = (
            scope.receipt,
            crate::channel_turn::channel_of_conversation(scope.chat),
        ) {
            if let Some(memory) = crate::channel_memory::chat_memory(pool, channel).await? {
                history.push(memory);
            }
            if let Some(discussion) =
                crate::channel_discussion::recent_discussion(pool, channel, receipt).await?
            {
                text.push_str(crate::channel_turn::GROUP_PARTICIPATION);
                history.push(discussion);
            }
        }
        let mut message = Message::new(uuid::Uuid::new_v4().to_string(), Role::System, text);
        message.cache_breakpoint = Some(true);
        for skill in self.selected {
            crate::dreaming::exposure::record(pool, bot, "skill", &skill.name, &skill.hash).await;
        }
        Ok(message)
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
