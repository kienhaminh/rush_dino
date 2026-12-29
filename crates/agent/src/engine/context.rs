//! Turn context shared by Main and inbox deliveries. The bot definition is stable;
//! the harness adds only instructions and session data applicable to this request.
pub(crate) mod tools;

use rushdino_common::{
    models::{Message, Role},
    prompt, Result,
};
use sqlx::SqlitePool;

use crate::{
    agent_manager::AgentTemplate, pinned_instructions::PinnedInstructions,
    skill_manager::LoadedSkill, system_prompt::runtime_prompt,
};

pub fn title_from(input: &str) -> &str {
    if input.len() <= 60 {
        return input;
    }
    &input[..input.floor_char_boundary(60)]
}

#[derive(Debug)]
pub(crate) enum Audience {
    Outside,
    Team,
    Personal,
    DesktopMain,
}

pub(crate) struct TurnEnvelope<'a> {
    pub policy_key: &'a str,
    pub chat: &'a str,
    pub mission: Option<&'a str>,
    pub space: &'a crate::space_binding::SpaceBinding,
    pub receipt: Option<&'a str>,
    pub audience: Audience,
}

pub(crate) struct TurnContext<'a> {
    pub bot: &'a AgentTemplate,
    pub scope: TurnEnvelope<'a>,
    pub source: Option<&'a str>,
    pub selected: &'a [LoadedSkill],
}

fn selected_skills_prompt(skills: &[LoadedSkill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut prompt = String::from(concat!(prompt!(context.selected_skills), "\n"));
    for skill in skills {
        prompt.push_str(&format!(
            concat!("\n", prompt!(context.selected_skill), "\n"),
            skill.name, skill.description, skill.path, skill.hash, skill.instructions
        ));
    }
    Some(prompt)
}

impl TurnContext<'_> {
    pub async fn prepare(
        &self,
        pool: &SqlitePool,
        pins: PinnedInstructions,
        history: &mut Vec<Message>,
    ) -> Result<Message> {
        let query = history
            .last()
            .map(|m| m.content.clone())
            .unwrap_or_default();
        self.prepare_with_query(pool, pins, history, &query, None, Default::default())
            .await
    }

    pub(crate) async fn prepare_with_query(
        &self,
        pool: &SqlitePool,
        pins: PinnedInstructions,
        history: &mut Vec<Message>,
        query: &str,
        jev: Option<&crate::jev::JevClient>,
        environment: crate::memory::unified::RecallEnvironment<'_>,
    ) -> Result<Message> {
        let scope = &self.scope;
        let bot = self.bot.id.as_str();
        let group_turn = self.source == Some("group") || scope.chat.starts_with("group:");
        let personal =
            !group_turn && matches!(scope.audience, Audience::DesktopMain | Audience::Personal);
        let group = group_turn
            && !matches!(scope.audience, Audience::Outside)
            && crate::groups::wakes::group_of_conversation(scope.chat).is_some();
        let mut text = runtime_prompt(self.bot);
        // Trace fragment IDs only. Dynamic bodies can contain private pins and paths.
        let mut fragments = Vec::new();
        let mut append = |id: &'static str, section: &str| {
            let section = section.trim();
            if !section.is_empty() {
                fragments.push(id);
                text.push_str("\n\n");
                text.push_str(section);
            }
        };
        if (personal || group) && !query.trim().is_empty() {
            use crate::memory::unified;
            let scopes = unified::turn_scopes(pool, bot, scope.mission, scope.chat, true).await;
            let items = unified::relevant(pool, &scopes, query, 8, jev, false, environment).await?;
            let notes: Vec<_> = items
                .into_iter()
                .filter(|item| item.content.chars().count() <= 600)
                .take(3)
                .map(|item| item.content)
                .collect();
            if !notes.is_empty()
                && ((!group && jev.is_none())
                    || unified::turn_scopes(pool, bot, scope.mission, scope.chat, true).await
                        == scopes)
            {
                let mut msg = Message::new(
                    format!("memory:{bot}"),
                    Role::User,
                    format!(prompt!(context.memory), serde_json::json!(notes)),
                );
                msg.is_ephemeral = Some(true);
                history.insert(0, msg);
            }
        }
        let mut environment = Vec::new();
        if !matches!(scope.audience, Audience::Outside) {
            if let crate::space_binding::SpaceBinding::LegacyPinnedFolder { root, .. } = scope.space
            {
                if !root.as_os_str().is_empty() {
                    environment.push(format!(prompt!(context.folder), root.display()));
                }
            }
        }
        if self.source == Some("background") {
            environment.push(prompt!(desktop.ui_action).to_owned());
        }
        if let Some(hint) = self
            .source
            .and_then(crate::reply_surface::reply_surface_hint)
        {
            if !scope.space.is_space() || hint != crate::reply_surface::WIDE_CHAT_HINT {
                environment.push(hint.to_owned());
            }
        }
        if !environment.is_empty() {
            append(
                "environment",
                &format!("# Environment\n\n{}", environment.join("\n\n")),
            );
        }
        if !group_turn && !matches!(scope.audience, Audience::Outside) {
            use crate::pinned_instructions::{render, titled, topical_body};
            let owner = if personal { bot } else { "" };
            let applicable = pins.applicable_for(owner, query).await?;
            let (standing, topical) =
                applicable.split_at(applicable.partition_point(|p| p.always_apply));
            if let Some(body) = render(standing) {
                append("pins", &titled(&body));
            }
            if let Some(body) = topical_body(topical, !standing.is_empty()) {
                let mut msg = Message::new(format!("pins:{bot}"), Role::User, body);
                msg.is_ephemeral = Some(true);
                history.insert(0, msg);
            }
        }
        if let Some(skill) = selected_skills_prompt(self.selected) {
            append("selected-skills", &skill);
        }
        let timing = rushdino_common::timing::Stage::new("context_hub", "prepare");
        let policies =
            crate::context_policy::for_turn(pool, scope.policy_key, bot, scope.chat, scope.mission)
                .await?;
        if !policies.is_empty() {
            fragments.push("policies");
            text.push_str(&policies);
        }
        timing.finish();
        if let Some(channel) = crate::channel_turn::channel_of_conversation(scope.chat) {
            if let Some(memory) =
                crate::channel_memory::chat_memory(pool, channel, query, jev).await?
            {
                history.push(memory);
            }
            if let Some(receipt) = scope.receipt {
                if let Some(discussion) =
                    crate::channel_discussion::recent_discussion(pool, channel, receipt).await?
                {
                    fragments.push("channel-group");
                    text.push_str(crate::channel_turn::GROUP_PARTICIPATION);
                    history.push(discussion);
                }
            }
        }
        tracing::debug!(
            catalog_revision = 4,
            audience = ?scope.audience,
            surface = ?self.source,
            ?fragments,
            "assembled bot prompt with additional guidance"
        );
        let mut message = Message::new(uuid::Uuid::new_v4().to_string(), Role::System, text);
        message.cache_breakpoint = Some(true);
        for skill in self.selected {
            crate::memory::exposure::record(pool, bot, "skill", &skill.name, &skill.hash).await;
        }
        Ok(message)
    }
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
