//! Bot roster, hydration, profile/runtime views, mutations, and direct-message previews.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sqlx::Row;

use rushdino_agent::{team_ops::AssignWorkInput, AgentTemplate, PersistTeammateInput};
use rushdino_common::{AppError, Result};

use super::{
    agent_workspace, format_bytes, is_valid_agent_id, offline_agent_manager, AgentFileRecord,
};
use crate::{
    agent_runtime_view::{self, AgentSkillRecord, AgentToolSection},
    state::AppState,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDirectMessagePreview {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rich_content: Option<rushdino_common::RichContent>,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListItem {
    pub id: String,
    pub slug: String,
    pub is_main: bool,
    pub name: String,
    pub emoji: String,
    pub workspace: String,
    pub description: String,
    pub system_prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    pub inbox_enabled: bool,
    pub data_capable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_tags: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<rushdino_agent::BotAvatarSpec>,
    /// Manager UUID. Absent for Main.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<String>,
    /// Whether this bot's own auto-pull of its next board task is paused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub autopull_paused: bool,
    /// The capability tier chosen for this agent: fast, balanced or deep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    /// An optional provider profile id paired with a pinned model on this agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// An exact model name pinned on this agent, which wins over the tier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Optional reasoning effort override configured on this agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The model the next turn runs on, and whether it is `pinned`, from the `tier` or the `default`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<&'static str>,
    pub mood: rushdino_agent::AgentMood,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<rushdino_agent::AgentActivity>,
    /// Title of the plan step the bot's running turn is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_step: Option<String>,
    pub pending_inbox_count: usize,
    pub pending_approval_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<rushdino_agent::AgentOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_outcome_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_direct_message: Option<AgentDirectMessagePreview>,
    #[serde(flatten)]
    pub health: rushdino_agent::safety::ItemHealth,
}

pub(crate) fn agent_to_list_item(
    agent: rushdino_agent::AgentTemplate,
    workspace: String,
) -> AgentListItem {
    let data_capable = rushdino_agent::teammate_is_data_capable(&agent);
    let display_name = agent.label();
    AgentListItem {
        id: agent.id.clone(),
        slug: agent.slug,
        is_main: agent.is_main,
        name: display_name,
        emoji: agent.icon.unwrap_or_else(|| "🤖".to_owned()),
        workspace,
        description: agent.description,
        system_prompt: agent.system_prompt,
        rules: agent.rules,
        inbox_enabled: agent.inbox_enabled,
        data_capable,
        claim_tags: agent.claim_tags,
        temperament: agent.temperament,
        color: agent.color,
        avatar: agent.avatar,
        reports_to: None,
        autopull_paused: false,
        model_tier: agent.model_tier,
        profile_id: agent.profile_id,
        model: agent.model,
        effort: agent.effort.map(|level| level.as_str().to_owned()),
        resolved_model: None,
        model_source: None,
        mood: rushdino_agent::AgentMood::Idle,
        active_task: None,
        activity: None,
        current_step: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome: None,
        last_outcome_at: None,
        last_direct_message: None,
        health: Default::default(),
    }
}

pub(crate) async fn hydrate_agent_items(
    state: &AppState,
    agents: Vec<AgentTemplate>,
) -> Result<Vec<AgentListItem>> {
    if agents.is_empty() {
        return Ok(Vec::new());
    }
    let engine = state.engine_opt();
    let agents_dir = state.config().data_dir.join("agents");
    let agent_ids: Vec<String> = agents.iter().map(|agent| agent.id.clone()).collect();
    let pending_inputs = state.input_gate.list_pending();
    let mut statuses = match engine.as_ref() {
        Some(engine) => {
            engine
                .derive_agent_statuses(&agent_ids, &pending_inputs)
                .await?
        }
        None => {
            rushdino_agent::derive_agent_statuses(
                state.pool().as_ref(),
                state.runtime.safety().auto_pause.as_ref(),
                &pending_inputs,
                &agent_ids,
            )
            .await?
        }
    };
    let org = rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool())
        .org()
        .await?;
    let paused: HashSet<String> =
        sqlx::query_scalar("SELECT id FROM bots WHERE autopull_paused <> 0")
            .fetch_all(state.pool().as_ref())
            .await?
            .into_iter()
            .collect();
    let latest_direct = latest_direct_messages_by_agent(state.pool().as_ref()).await?;
    Ok(agents
        .into_iter()
        .map(|agent| {
            let workspace = agent_workspace(&agents_dir, &agent.id);
            let reports_to = org.manager_of(&agent.id).map(str::to_owned);
            let autopull_paused = paused.contains(&agent.id);
            let status = statuses.remove(&agent.id).unwrap_or_default();
            let last_direct_message = if agent.is_main {
                None
            } else {
                latest_direct
                    .get(&agent.id)
                    .into_iter()
                    .chain(
                        (!agent.slug.is_empty())
                            .then(|| latest_direct.get(&agent.slug))
                            .flatten(),
                    )
                    .max_by(|a, b| {
                        (a.created_at.as_str(), a.id.as_str())
                            .cmp(&(b.created_at.as_str(), b.id.as_str()))
                    })
                    .cloned()
            };
            let (resolved_model, model_source) = match (&agent.profile_id, &agent.model) {
                (Some(pid), Some(m)) if !pid.trim().is_empty() && !m.trim().is_empty() => {
                    (Some(m.clone()), Some("pinned"))
                }
                _ => match engine.as_ref() {
                    Some(engine) => {
                        let choice = engine.resolve_agent_model(&agent);
                        (Some(choice.model), Some(choice.source))
                    }
                    None => (agent.model.clone(), agent.model.as_ref().map(|_| "pinned")),
                },
            };
            AgentListItem {
                mood: status.mood,
                active_task: status.active_task,
                activity: status.activity,
                current_step: status.current_step,
                pending_inbox_count: status.pending_inbox_count,
                pending_approval_count: status.pending_approval_count,
                last_completed_at: status.last_completed_at,
                last_outcome: status.last_outcome,
                last_outcome_at: status.last_outcome_at,
                last_direct_message,
                health: status.health,
                resolved_model,
                model_source,
                reports_to,
                autopull_paused,
                ..agent_to_list_item(agent, workspace)
            }
        })
        .collect())
}

pub(crate) async fn hydrate_agent_item(
    state: &AppState,
    agent: AgentTemplate,
) -> Result<AgentListItem> {
    Ok(hydrate_agent_items(state, vec![agent])
        .await?
        .into_iter()
        .next()
        .expect("single agent hydrated into single item"))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeResponse {
    pub files: Vec<AgentFileRecord>,
    pub tools_profile: String,
    pub tool_sections: Vec<AgentToolSection>,
    pub skills: Vec<AgentSkillRecord>,
}

pub(crate) async fn list_agents(state: &AppState) -> Result<Vec<AgentListItem>> {
    let mut items = match state.engine_opt() {
        Some(engine) => engine.list_agent_templates(),
        None => {
            let offline = offline_agent_manager(&state.runtime).await?;
            rushdino_agent::list_teammates(&offline)
        }
    };
    items.sort_by(|a, b| a.id.cmp(&b.id));
    hydrate_agent_items(state, items).await
}

pub(crate) async fn get_main_agent(state: &AppState) -> Result<AgentListItem> {
    let template = match state.engine_opt() {
        Some(engine) => engine.agent_manager().get_main(),
        None => offline_agent_manager(&state.runtime).await?.get_main(),
    };
    hydrate_agent_item(state, template).await
}

pub(crate) async fn get_agent(state: &AppState, id: &str) -> Result<AgentListItem> {
    if !is_valid_agent_id(id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    if id == rushdino_agent::agent_manager::MAIN_BOT_SLUG {
        return get_main_agent(state).await;
    }
    let agent = match state.engine_opt() {
        Some(engine) => engine.get_agent_template(id),
        None => offline_agent_manager(&state.runtime).await?.get(id),
    }
    .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    hydrate_agent_item(state, agent).await
}

pub(crate) async fn update_agent(
    state: &AppState,
    id: &str,
    mut input: PersistTeammateInput,
) -> Result<AgentListItem> {
    if !is_valid_agent_id(id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    if id != rushdino_agent::agent_manager::MAIN_BOT_SLUG {
        let exists = match state.engine_opt() {
            Some(engine) => engine.get_agent_template(id).is_some(),
            None => offline_agent_manager(&state.runtime)
                .await?
                .get(id)
                .is_some(),
        };
        if !exists {
            return Err(AppError::NotFound(format!("unknown agent: {id}")));
        }
    }
    input.name = rushdino_common::bot_identity::resolve(&state.pool(), id).await?;
    input.create = false;
    persist_agent(state, input).await
}

pub(crate) async fn get_agent_runtime(state: &AppState, id: &str) -> Result<AgentRuntimeResponse> {
    if !is_valid_agent_id(id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let engine = state.engine_opt();
    let agent = match engine.as_ref() {
        Some(engine) => engine.get_agent_template(id),
        None => offline_agent_manager(&state.runtime).await?.get(id),
    }
    .ok_or_else(|| AppError::Validation(format!("unknown agent: {id}")))?;

    let id = &agent.id;
    let file = AgentFileRecord {
        name: "instructions.md".to_owned(),
        path: format!("db:bots/{id}"),
        size: format_bytes(agent.system_prompt.len() as u64),
        updated_at: "Database".to_owned(),
        missing: false,
        content: agent.system_prompt.clone(),
    };

    let (tool_sections, skills) = match engine.as_ref() {
        Some(engine) => (
            agent_runtime_view::tool_sections(engine, &agent).await?,
            agent_runtime_view::skills(engine, &agent),
        ),
        None => (Vec::new(), Vec::new()),
    };

    Ok(AgentRuntimeResponse {
        files: vec![file],
        tools_profile: "runtime".to_owned(),
        tool_sections,
        skills,
    })
}

pub(crate) async fn delete_agent(state: &AppState, agent_id: &str) -> Result<()> {
    if !is_valid_agent_id(agent_id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let resolved = rushdino_common::bot_identity::resolve(&state.pool(), agent_id).await?;
    let agent_id = resolved.as_str();
    match state.engine_opt() {
        Some(engine) => engine.delete_agent_template(agent_id).await?,
        None => {
            offline_agent_manager(&state.runtime)
                .await?
                .delete_bot(agent_id)
                .await?;
            if let Err(error) = state.telegram.cleanup_deleted_bot(state, agent_id).await {
                tracing::warn!(agent_id = %agent_id, %error, "failed to clean up deleted bot Telegram token");
            }
        }
    }
    Ok(())
}

pub(crate) async fn persist_agent(
    state: &AppState,
    input: PersistTeammateInput,
) -> Result<AgentListItem> {
    let template = match state.engine_opt() {
        Some(engine) => engine.persist_teammate(input).await?,
        None => {
            let offline = offline_agent_manager(&state.runtime).await?;
            rushdino_agent::persist_teammate_async(&offline, input).await?
        }
    };
    hydrate_agent_item(state, template).await
}

/// Resolve human selectors at read boundaries. Deleted UUIDs and historical
/// unmapped keys must remain queryable without being redirected to a new bot.
pub(crate) async fn bot_filter(state: &AppState, selector: &str) -> Result<String> {
    let selector = selector.trim();
    if let Ok(uuid) = uuid::Uuid::try_parse(selector) {
        return Ok(uuid.to_string());
    }
    match rushdino_common::bot_identity::resolve(&state.pool(), selector).await {
        Ok(id) => Ok(id),
        Err(AppError::NotFound(_)) => Ok(selector.to_owned()),
        Err(error) => Err(error),
    }
}

pub(crate) async fn optional_bot_filter(
    state: &AppState,
    selector: Option<&str>,
) -> Result<Option<String>> {
    match selector {
        Some(id) => Ok(Some(bot_filter(state, id).await?)),
        None => Ok(None),
    }
}

pub(crate) async fn resume_agent(state: &AppState, id: &str) -> Result<AgentListItem> {
    let engine = state.engine()?;
    let agent = engine
        .get_agent_template(id)
        .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    state
        .runtime
        .safety()
        .auto_pause
        .reset(rushdino_agent::safety::ItemKind::Agent, &agent.id)
        .await?;
    hydrate_agent_item(state, agent).await
}

pub(crate) async fn assign_agent_work(
    state: &AppState,
    id: String,
    message: String,
    request_id: Option<String>,
) -> Result<rushdino_agent::AssignmentRecord> {
    let engine = state.engine()?;
    if id.trim().is_empty() {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    if let Ok(resolved_id) = engine
        .agent_manager()
        .resolve(&rushdino_agent::team_ops::normalize_agent_name(&id))
    {
        let peer_conv_id = rushdino_agent::operator_chat::home_id(&resolved_id);
        if crate::question_reply::answer_waiting_request(state, &peer_conv_id, &message)
            .await?
            .is_some()
        {
            return engine
                .record_handled_direct_operator_message(&resolved_id, &message)
                .await;
        }
    }
    let input = AssignWorkInput {
        agent_id: id,
        message,
    };
    match request_id {
        Some(request_id) => engine.assign_work_to_agent_once(input, &request_id).await,
        None => engine.assign_work_to_agent(input, None).await,
    }
}

async fn latest_direct_messages_by_agent(
    pool: &sqlx::SqlitePool,
) -> Result<HashMap<String, AgentDirectMessagePreview>> {
    let rows = sqlx::query(
        r#"
        WITH direct_candidates AS (
            SELECT
                m.id,
                m.from_agent,
                m.to_agent,
                m.content,
                m.rich_content,
                m.created_at,
                CASE
                    WHEN m.from_agent IN ('operator', 'user') THEN m.to_agent
                    ELSE m.from_agent
                END AS peer_id
            FROM bot_messages m
            WHERE (
                (m.from_agent IN ('operator', 'user')
                    AND m.to_agent NOT IN ('operator', 'user')
                    AND m.to_agent NOT LIKE 'system:%'
                    AND m.to_agent NOT LIKE 'channel:%')
                OR (m.to_agent IN ('operator', 'user')
                    AND m.from_agent NOT IN ('operator', 'user')
                    AND m.from_agent NOT LIKE 'system:%'
                    AND m.from_agent NOT LIKE 'channel:%')
            )
            AND substr(ltrim(m.content, ' ' || char(9) || char(10) || char(13)), 1, 12) <> '[Board task:'
            AND NOT (
                m.to_agent IN ('operator', 'user')
                AND m.reply_to_message_id IS NOT NULL
                AND EXISTS (
                    SELECT 1 FROM bot_messages parent
                    WHERE parent.id = m.reply_to_message_id
                      AND parent.from_agent IN ('operator', 'user')
                      AND substr(ltrim(parent.content, ' ' || char(9) || char(10) || char(13)), 1, 12) = '[Board task:'
                )
            )
        ),
        ranked AS (
            SELECT
                id,
                from_agent,
                to_agent,
                content,
                rich_content,
                created_at,
                peer_id,
                ROW_NUMBER() OVER (PARTITION BY peer_id ORDER BY created_at DESC, id DESC) AS rn
            FROM direct_candidates
        )
        SELECT id, from_agent, to_agent, content, rich_content, created_at, peer_id
        FROM ranked
        WHERE rn = 1
        "#,
    )
    .fetch_all(pool)
    .await?;

    let mut out = HashMap::with_capacity(rows.len());
    for row in rows {
        let peer_id: String = row.try_get("peer_id")?;
        let rich_content = row
            .try_get::<Option<String>, _>("rich_content")?
            .and_then(|raw| serde_json::from_str::<rushdino_common::RichContent>(&raw).ok());
        out.insert(
            peer_id,
            AgentDirectMessagePreview {
                id: row.try_get("id")?,
                from_agent: row.try_get("from_agent")?,
                to_agent: row.try_get("to_agent")?,
                content: row.try_get("content")?,
                rich_content,
                created_at: row.try_get("created_at")?,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn insert_msg(
        pool: &sqlx::SqlitePool,
        id: &str,
        from_agent: &str,
        to_agent: &str,
        content: &str,
        created_at: &str,
        reply_to: Option<&str>,
    ) {
        sqlx::query(
            "INSERT INTO bot_messages (id, from_agent, to_agent, content, read, state, reply_to_message_id, created_at) \
             VALUES (?1, ?2, ?3, ?4, 1, 'processed', ?5, ?6)",
        )
        .bind(id)
        .bind(from_agent)
        .bind(to_agent)
        .bind(content)
        .bind(reply_to)
        .bind(created_at)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn latest_direct_messages_ignores_bot_to_bot_and_board_wakes() {
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
            .await
            .unwrap();

        // Pip: older direct human<->bot message, newer bot-to-bot messages and channel messages.
        insert_msg(
            &pool,
            "m-pip-direct",
            "pip",
            "operator",
            "Hi, I'm Pip.",
            "2026-12-16T09:00:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-pip-bot",
            "vale",
            "pip",
            "Agreed. Your positioning matches.",
            "2026-12-16T10:00:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-pip-channel",
            "pip",
            "channel:tg-1",
            "Channel reply",
            "2026-12-16T10:30:00Z",
            None,
        )
        .await;

        // Nora: ONLY bot-to-bot, system board wake, and legacy operator board wake + reply.
        insert_msg(
            &pool,
            "m-nora-bot",
            "nora",
            "ethan",
            "Đã đọc AGENTS.md và review snaps...",
            "2026-12-16T10:15:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-nora-sysboard",
            "system:board",
            "nora",
            "[Board task: Audit desktop]",
            "2026-12-16T10:20:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-nora-legacy-wake",
            "operator",
            "nora",
            "[Board task: Legacy wake]",
            "2026-12-16T10:25:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-nora-legacy-reply",
            "nora",
            "operator",
            "Finished legacy board card.",
            "2026-12-16T10:26:00Z",
            Some("m-nora-legacy-wake"),
        )
        .await;

        // Vale: human sent latest message.
        insert_msg(
            &pool,
            "m-vale-1",
            "vale",
            "operator",
            "Earlier answer",
            "2026-12-16T08:00:00Z",
            None,
        )
        .await;
        insert_msg(
            &pool,
            "m-vale-2",
            "user",
            "vale",
            "Please test signup",
            "2026-12-16T11:00:00Z",
            None,
        )
        .await;

        let latest = latest_direct_messages_by_agent(&pool).await.unwrap();
        assert_eq!(
            latest.get("pip").map(|m| m.id.as_str()),
            Some("m-pip-direct")
        );
        assert!(!latest.contains_key("nora"));
        assert_eq!(latest.get("vale").map(|m| m.id.as_str()), Some("m-vale-2"));
    }
}
