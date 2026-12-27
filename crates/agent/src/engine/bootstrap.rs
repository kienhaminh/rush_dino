//! Turn context shared by Main and inbox deliveries. The bot definition is stable;
//! the harness adds only instructions and session data applicable to this request.
use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    Result,
};
use sqlx::SqlitePool;

use crate::{
    agent_manager::AgentTemplate, pinned_instructions::PinnedInstructions,
    skill_manager::LoadedSkill, system_prompt::runtime_prompt, tool_registry::SessionToolContext,
};

async fn team_roster(pool: &SqlitePool, bot: &str) -> Result<Option<(Message, Option<Message>)>> {
    let has_peers: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE is_main = 0)")
        .fetch_one(pool)
        .await?;
    if !has_peers {
        return Ok(None);
    }
    let rows: Vec<(String, String, String, String, bool)> = sqlx::query_as(
        "SELECT b.id, b.slug, COALESCE(b.team_role, ''), substr(b.description, 1, 100), \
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
    let mut paused_slugs = Vec::new();
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, slug, team_role, role, paused)| {
            if paused {
                paused_slugs.push(format!("@{slug}"));
            }
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), serde_json::Value::String(id));
            obj.insert("slug".into(), serde_json::Value::String(slug));
            let team_role = team_role.trim();
            if !team_role.is_empty() {
                obj.insert(
                    "team_role".into(),
                    serde_json::Value::String(team_role.to_owned()),
                );
            }
            let role = role.trim();
            if !role.is_empty() {
                obj.insert("role".into(), serde_json::Value::String(role.to_owned()));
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
    let paused_tail = (!paused_slugs.is_empty()).then(|| {
        let mut msg = Message::new(
            format!("roster-paused:{bot}"),
            Role::User,
            format!(
                "Currently paused teammates (data only): {}.",
                paused_slugs.join(", ")
            ),
        );
        msg.is_ephemeral = Some(true);
        msg
    });
    Ok(Some((data, paused_tail)))
}

async fn has_seat_notes(pool: &SqlitePool, bot: &str) -> Result<bool> {
    let text: Option<String> = sqlx::query_scalar(
        "SELECT text FROM bot_notes WHERE bot_id = ?1 ORDER BY version DESC LIMIT 1",
    )
    .bind(bot)
    .fetch_optional(pool)
    .await?;
    Ok(text.is_some_and(|t| !t.trim().is_empty()))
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

fn map_audience(audience: &Audience) -> rushdino_context::AudienceKind {
    match audience {
        Audience::Outside => rushdino_context::AudienceKind::Outside,
        Audience::Team => rushdino_context::AudienceKind::Team,
        Audience::Personal => rushdino_context::AudienceKind::Personal,
        Audience::DesktopMain => rushdino_context::AudienceKind::DesktopMain,
    }
}

async fn prepare_context_map(
    pool: &SqlitePool,
    bot: &str,
    scope: &TurnEnvelope<'_>,
    history: &[Message],
) -> Result<Option<rushdino_context::store::MapSnapshotRecord>> {
    if scope.event.trim().is_empty() {
        return Ok(None);
    }
    if let Some(existing) = rushdino_context::get_snapshot(pool, scope.event, bot).await? {
        return Ok(Some(existing));
    }
    let audience = map_audience(&scope.audience);
    let viewer = rushdino_context::ViewerScope::load_for_turn_with_conversation(
        pool,
        bot,
        audience,
        scope.mission,
        Some(scope.chat),
    )
    .await?;
    let trigger_text = scope
        .trigger_text
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            history
                .iter()
                .rev()
                .find(|m| m.role == Role::User && m.is_ephemeral != Some(true))
                .map(|m| m.content.clone())
                .unwrap_or_default()
        });
    let trigger_node_id = scope
        .trigger_node_id
        .map(str::to_owned)
        .or_else(|| scope.receipt.map(rushdino_context::msg_node_id));
    let now = chrono::Utc::now().to_rfc3339();
    let input = rushdino_context::WakeBuildInput {
        event_key: scope.event.to_owned(),
        viewer_bot: bot.to_owned(),
        trigger_node_id,
        trigger_text,
        mission_id: scope.mission.map(str::to_owned),
        now_rfc3339: now.clone(),
        memory_seed_ids: Vec::new(),
    };
    let built = rushdino_context::build_context_map(
        pool,
        &input,
        &viewer,
        &rushdino_context::MapConfig::default(),
    )
    .await?;
    let snap = rushdino_context::store::MapSnapshotRecord {
        event_key: scope.event.to_owned(),
        bot_id: bot.to_owned(),
        algo_version: built.manifest.algo_version.clone(),
        rendered_text: built.rendered_text,
        manifest: built.manifest,
        token_estimate: built.token_estimate,
        build_us: built.build_us,
        created_at: now,
    };
    rushdino_context::save_snapshot(pool, &snap).await?;
    Ok(Some(snap))
}

/// Identifiers come from admission. Main and inbox use different event namespaces.
pub(crate) struct TurnEnvelope<'a> {
    pub event: &'a str,
    pub policy_key: &'a str,
    pub chat: &'a str,
    pub mission: Option<&'a str>,
    pub space: &'a crate::space_binding::SpaceBinding,
    pub receipt: Option<&'a str>,
    pub trigger_text: Option<&'a str>,
    pub trigger_node_id: Option<&'a str>,
    pub audience: Audience,
}

pub(crate) struct TurnContext<'a> {
    pub bot: &'a AgentTemplate,
    pub tools: &'a SessionToolContext,
    pub scope: TurnEnvelope<'a>,
    pub source: Option<&'a str>,
    pub selected: &'a [LoadedSkill],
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
        let is_background = matches!(self.source, Some("background" | "subagent"));
        let internal_work_turn =
            !matches!(scope.audience, Audience::Outside) && !is_group_turn && !is_background;
        let mut prefix_ephemeral = Vec::new();
        let mut tail_ephemeral = Vec::new();
        if !matches!(scope.audience, Audience::Outside) {
            for guide in self.tools.active_prompt_guides(scope.space) {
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
                if self.tools.has_workspace_tool("message_bot")
                    || self.tools.has_workspace_tool("group_chat")
                {
                    append("teamwork", chat_prompt!(teamwork.coordination));
                    if !self.bot.description.trim().is_empty() {
                        append(
                            "role",
                            &format!(chat_prompt!(teamwork.role), self.bot.description.trim()),
                        );
                    }
                    if let Some((roster, paused_tail)) = team_roster(pool, bot).await? {
                        prefix_ephemeral.push(roster);
                        if let Some(paused) = paused_tail {
                            tail_ephemeral.push(paused);
                        }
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
                if has_seat_notes(pool, bot).await? {
                    let mut hint = Message::new(
                        format!("seat-notes-hint:{bot}"),
                        Role::User,
                        "You also have saved seat notes (use memory read_self to inspect).",
                    );
                    hint.is_ephemeral = Some(true);
                    tail_ephemeral.push(hint);
                }
            }
            match scope.space {
                crate::space_binding::SpaceBinding::LegacyPinnedFolder { root, .. }
                    if !root.as_os_str().is_empty() =>
                {
                    append(
                        "space",
                        &format!(chat_prompt!(space.folder), root.display()),
                    );
                }
                crate::space_binding::SpaceBinding::DesktopSpace { .. }
                | crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. }
                | crate::space_binding::SpaceBinding::None => {}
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
            .map(|hint| match scope.space {
                crate::space_binding::SpaceBinding::DesktopSpace { .. }
                | crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. }
                    if hint == crate::reply_surface::WIDE_CHAT_HINT =>
                {
                    crate::reply_surface::SPACE_CHAT_HINT
                }
                crate::space_binding::SpaceBinding::DesktopSpace { .. }
                | crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. }
                | crate::space_binding::SpaceBinding::None => hint,
            })
        {
            append("reply-surface", hint);
        }
        if let Some(skill) = super::assistant_runs::selected_skills_prompt(self.selected) {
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
            if let Some(memory) = crate::channel_memory::chat_memory(pool, channel).await? {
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
        if !matches!(scope.audience, Audience::Outside) && !is_background {
            let group_id = crate::groups::wakes::group_of_conversation(scope.chat);
            match crate::team::live_state::live_team_state(
                pool,
                self.tools.activity(),
                bot,
                group_id,
            )
            .await
            {
                Ok(Some(live_msg)) => tail_ephemeral.push(live_msg),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, bot, "failed to build live team state");
                }
            }
        }
        if !prefix_ephemeral.is_empty() {
            history.splice(0..0, prefix_ephemeral);
        }
        if !tail_ephemeral.is_empty() {
            history.extend(tail_ephemeral);
        }
        if !matches!(scope.audience, Audience::Outside) {
            match prepare_context_map(pool, bot, scope, history).await {
                Ok(Some(snap)) => {
                    let has_related_context = snap.manifest.node_ids.iter().any(|id| {
                        scope.trigger_node_id != Some(id.as_str())
                            && scope.receipt.map(rushdino_context::msg_node_id).as_deref()
                                != Some(id.as_str())
                    });
                    let inject = has_related_context && !snap.rendered_text.is_empty();
                    tracing::debug!(
                        target: "context_map",
                        event = scope.event,
                        bot,
                        tokens = snap.token_estimate,
                        build_us = snap.build_us,
                        nodes = snap.manifest.node_ids.len(),
                        injected = inject,
                        "context map snapshot ready"
                    );
                    if inject {
                        let rendered = if is_background {
                            snap.rendered_text.replace(
                                "use `memory` for past dialogue/self notes.",
                                "use `memory` for past dialogue.",
                            )
                        } else {
                            snap.rendered_text
                        };
                        let mut map_msg = Message::new(
                            format!("context-map:{}", scope.event),
                            Role::User,
                            rendered,
                        );
                        map_msg.is_ephemeral = Some(true);
                        history.push(map_msg);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, event = scope.event, bot, "context map snapshot failed");
                }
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
            crate::memory::exposure::record(pool, bot, "skill", &skill.name, &skill.hash).await;
        }
        Ok(message)
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
