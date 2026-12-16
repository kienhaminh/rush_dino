//! Turn context shared by Main and inbox deliveries. The bot definition is stable;
//! the harness adds only instructions and session data applicable to this request.
use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    Result,
};
use sqlx::SqlitePool;
use std::path::Path;

use crate::{
    agent_manager::AgentTemplate, pinned_instructions::PinnedInstructions,
    skill_manager::LoadedSkill, system_prompt::runtime_prompt, tool_registry::SessionToolContext,
};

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
        format!(chat_prompt!(teamwork.board), serde_json::json!(rows)),
    );
    data.is_ephemeral = Some(true);
    Ok(Some(data))
}

async fn team_roster(pool: &SqlitePool, bot: &str) -> Result<Option<Message>> {
    let has_peers: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE is_main = 0)")
        .fetch_one(pool)
        .await?;
    if !has_peers {
        return Ok(None);
    }
    let rows: Vec<(String, String, String, String, String, bool)> = sqlx::query_as(
        "SELECT b.id, b.slug, substr(b.description, 1, 100), COALESCE(b.claim_tags, ''), COALESCE(b.reports_to, ''), \
                EXISTS(SELECT 1 FROM auto_pause p WHERE p.item_kind = 'agent' AND p.item_id = b.id AND p.paused_reason IS NOT NULL) AS paused \
         FROM bots b \
         WHERE b.id <> ?1 AND (b.is_main = 1 OR b.inbox_enabled = 1) \
         ORDER BY b.is_main DESC, b.slug ASC \
         LIMIT 16",
    )
    .bind(bot)
    .fetch_all(pool)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, slug, role, tags, reports_to, paused)| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), serde_json::Value::String(id));
            obj.insert("slug".into(), serde_json::Value::String(slug));
            obj.insert(
                "status".into(),
                serde_json::Value::String(if paused { "paused" } else { "ready" }.into()),
            );
            let role = role.trim();
            if !role.is_empty() {
                obj.insert("role".into(), serde_json::Value::String(role.to_owned()));
            }
            let tags = tags.trim();
            if !tags.is_empty() {
                obj.insert("tags".into(), serde_json::Value::String(tags.to_owned()));
            }
            let reports_to = reports_to.trim();
            if !reports_to.is_empty() {
                obj.insert(
                    "reports_to".into(),
                    serde_json::Value::String(reports_to.to_owned()),
                );
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    let mut data = Message::new(
        format!("roster:{bot}"),
        Role::User,
        format!(
            chat_prompt!(teamwork.roster),
            serde_json::Value::Array(items)
        ),
    );
    data.is_ephemeral = Some(true);
    Ok(Some(data))
}

fn assigned_skills_line(raw: Option<&str>) -> Option<String> {
    let joined = raw?
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(12)
        .collect::<Vec<_>>()
        .join(", ");
    if joined.is_empty() {
        return None;
    }
    if joined.chars().count() <= 240 {
        return Some(joined);
    }
    let clipped: String = joined.chars().take(240).collect();
    Some(format!("{clipped}…"))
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
        append("chat-style", chat_prompt!(core.chat_style));
        let direct_desktop =
            matches!(scope.audience, Audience::DesktopMain) || self.source == Some("desktop_peer");
        let is_group_turn = self.source == Some("group");
        let is_background = self.source == Some("background");
        let internal_work_turn =
            !matches!(scope.audience, Audience::Outside) && !is_group_turn && !is_background;
        let mut prefix_ephemeral = Vec::new();
        if !matches!(scope.audience, Audience::Outside) {
            for guide in self.tools.active_prompt_guides(scope.mission) {
                append("tool-guide", &guide);
            }
            // Keep personal advice and live work context out of shared or background turns.
            if internal_work_turn {
                if self.tools.has_workspace_tool("skill_search")
                    && self.tools.has_workspace_tool("skill_load")
                {
                    append("skill-search", chat_prompt!(desktop.skill_search));
                }
                if self.tools.has_workspace_tool("skill_load") {
                    if let Some(skills) = assigned_skills_line(self.bot.skills.as_deref()) {
                        append(
                            "assigned-skills",
                            &format!(chat_prompt!(teamwork.assigned_skills), skills),
                        );
                    }
                }
                if direct_desktop {
                    append("desktop", chat_prompt!(desktop.work));
                }
                if self.tools.has_workspace_tool("team_tasks") {
                    append("teamwork", chat_prompt!(teamwork.coordination));
                    if !self.bot.description.trim().is_empty() {
                        append(
                            "role",
                            &format!(chat_prompt!(teamwork.role), self.bot.description.trim()),
                        );
                    }
                    if let Some(work) = current_work(pool, bot).await? {
                        history.push(work);
                    }
                    if let Some(roster) = team_roster(pool, bot).await? {
                        prefix_ephemeral.push(roster);
                    }
                }
                if self.tools.has_workspace_tool("group_chat") {
                    append("group-chat", chat_prompt!(group.guidance));
                }
                if let Some(self_rules) = crate::bot_self::injected_self_rules(pool, bot).await? {
                    let mut rules_msg = Message::new(
                        format!("self-rules:{bot}"),
                        Role::User,
                        format!(chat_prompt!(teamwork.self_rules), self_rules),
                    );
                    rules_msg.is_ephemeral = Some(true);
                    prefix_ephemeral.push(rules_msg);
                }
            }
            if let Some(folder) = self.project {
                append(
                    "space",
                    &format!(chat_prompt!(space.folder), folder.display()),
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
            append("ui-action", chat_prompt!(desktop.ui_action));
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
        if !prefix_ephemeral.is_empty() {
            history.splice(0..0, prefix_ephemeral);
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
            crate::memory::exposure::record(pool, bot, "skill", &skill.name, &skill.hash).await;
        }
        Ok(message)
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
