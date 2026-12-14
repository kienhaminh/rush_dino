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

const ANALYSIS: &str = include_str!("../../../catalog/prompts/chat/analysis.md");

const PROPOSAL: &str = include_str!("../../../catalog/prompts/chat/proposal.md");

/// A fresh, bounded view for direct operator turns. Titles are board data, never instructions.
async fn current_work(pool: &SqlitePool, bot: &str) -> Result<Option<Message>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT status, substr(title, 1, 160) || COALESCE((SELECT ' · ' || w.state || ' for ' || w.waiting_for || ' · ' || substr(w.reason,1,120) FROM task_waits w WHERE w.task_id=bot_tasks.id AND w.state IN ('waiting','overdue')), '') FROM bot_tasks WHERE assigned_agent = ? \
         AND status IN ('in_progress','blocked','review') ORDER BY updated_at DESC, id LIMIT 6",
    )
    .bind(bot)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut data = Message::new(
        format!("board:{bot}"),
        Role::User,
        format!(
            include_str!("../../../catalog/prompts/chat/board.md"),
            serde_json::json!(rows)
        ),
    );
    data.is_ephemeral = Some(true);
    Ok(Some(data))
}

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
        let bot = self.bot.id.as_str();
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
        if !matches!(scope.audience, Audience::Outside) {
            for guide in self.tools.active_prompt_guides(scope.mission) {
                append("tool-guide", &guide);
            }
            // Keep personal advice and live work context out of shared conversations.
            if matches!(scope.audience, Audience::DesktopMain)
                || self.source == Some("desktop_peer")
            {
                if self.tools.has_workspace_tool("skill_search")
                    && self.tools.has_workspace_tool("skill_load")
                {
                    append(
                        "skill-search",
                        include_str!("../../../catalog/prompts/chat/skill-search.md"),
                    );
                }
                append(
                    "planning",
                    include_str!("../../../catalog/prompts/chat/planning.md"),
                );
                append("analysis", ANALYSIS);
                append("proposal", PROPOSAL);
                if self.tools.has_workspace_tool("team_tasks") {
                    append(
                        "delegation",
                        include_str!("../../../catalog/prompts/chat/delegation.md"),
                    );
                    append(
                        "team-board",
                        include_str!("../../../catalog/prompts/chat/team-board.md"),
                    );
                    if !self.bot.description.trim().is_empty() {
                        append(
                            "role",
                            &format!(
                                include_str!("../../../catalog/prompts/chat/role.md"),
                                self.bot.description.trim()
                            ),
                        );
                    }
                    if let Some(work) = current_work(pool, bot).await? {
                        history.push(work);
                    }
                }
                if self.tools.has_workspace_tool("group_chat") {
                    append(
                        "group-chat",
                        include_str!("../../../catalog/prompts/chat/group-chat.md"),
                    );
                }
            }
            if let Some(folder) = self.project {
                append(
                    "space",
                    &format!(
                        include_str!("../../../catalog/prompts/chat/space.md"),
                        folder.display()
                    ),
                );
            }
        }
        let pin_body = match scope.audience {
            Audience::Outside => None,
            Audience::Team => pins.section().await?,
            Audience::Personal | Audience::DesktopMain => pins.section_for(bot).await?,
        };
        if let Some(body) = pin_body {
            append("pins", &crate::pinned_instructions::titled(&body));
        }
        if self.source == Some("background") {
            append(
                "ui-action",
                include_str!("../../../catalog/prompts/chat/ui-action.md"),
            );
        }
        if let Some(hint) = self
            .source
            .and_then(crate::reply_surface::reply_surface_hint)
        {
            append("reply-surface", hint);
        }
        if let Some(skill) = super::assistant_runs::selected_skills_prompt(self.selected) {
            append("selected-skills", &skill);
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
        let policies =
            crate::context_policy::for_turn(pool, scope.policy_key, bot, scope.chat, scope.mission)
                .await?;
        if !policies.is_empty() {
            fragments.push("policies");
            text.push_str(&policies);
        }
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
                fragments.push("channel-group");
                text.push_str(crate::channel_turn::GROUP_PARTICIPATION);
                history.push(discussion);
            }
        }
        tracing::debug!(
            catalog_revision = 2,
            audience = ?scope.audience,
            surface = ?self.source,
            ?fragments,
            "assembled bot prompt with additional guidance"
        );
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
