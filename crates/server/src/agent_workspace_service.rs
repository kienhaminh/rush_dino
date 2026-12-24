//! Shared agent workspace, offline manager, skill, and view mapping helpers.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use rushdino_agent::{
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
    team_ops::{normalize_agent_name, AssignWorkInput},
    AgentLoop, AgentLoopRun, AgentLoopStore, AgentManager, AgentMessage, AgentTemplate,
    BotTaskStore, CreateAgentLoopInput, PersistTeammateInput, Skill, SkillManager,
    TaskCommentSummary, UpdateAgentLoopInput, UpdateBotTaskInput,
};
use rushdino_common::{AppConfig, AppError, Result};

use crate::{
    agent_runtime_view::{self, AgentSkillRecord, AgentToolSection},
    runtime_state::RuntimeState,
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileRecord {
    pub name: String,
    pub path: String,
    pub size: String,
    pub updated_at: String,
    pub missing: bool,
    pub content: String,
}

pub(crate) async fn offline_agent_manager(runtime: &RuntimeState) -> Result<AgentManager> {
    let manager = AgentManager::with_pool(runtime.pool(), runtime.config().data_dir.join("agents"));
    manager.hydrate().await?;
    Ok(manager)
}

pub(crate) fn offline_skill_manager(state: &AppState) -> SkillManager {
    let config = state.config();
    SkillManager::new(config.data_dir.join("skills"))
        .with_disabled(config.capabilities.disabled_skills.clone())
}

/// Skills RushDino ships; not editable or deletable via the API.
pub(crate) fn is_built_in_skill_name(name: &str) -> bool {
    rushdino_common::skills::is_bundled(name)
}

pub(crate) fn agent_workspace(agents_dir: &Path, agent_id: &str) -> String {
    agents_dir.join(agent_id).display().to_string()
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

pub(crate) fn parse_configured_ids(configured: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    configured
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
        .filter_map(|tool| {
            if seen.insert(tool.to_owned()) {
                Some(tool.to_owned())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn is_valid_agent_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains('/') && !id.contains('\\')
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRecord {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub tools: Vec<String>,
    /// Bundled / system skills — not editable or deletable via the dashboard API.
    pub is_built_in: bool,
    pub enabled: bool,
    /// Teammates that list the skill. Main can use any installed skill.
    pub used_by: Vec<SkillUser>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillUser {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillsListResponse {
    pub items: Vec<SkillRecord>,
}

#[derive(Debug, Serialize)]
pub struct SelectableSkill {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
}

#[derive(Debug, Serialize)]
pub struct SkillCatalogResponse {
    pub items: Vec<SelectableSkill>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpsertSkillRequest {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}

async fn skill_users_map(state: &AppState) -> Result<HashMap<String, Vec<SkillUser>>> {
    let templates = match state.engine_opt().as_ref() {
        Some(engine) => engine.list_agent_templates(),
        None => offline_agent_manager(&state.runtime).await?.list(),
    };
    let mut users = HashMap::<String, Vec<SkillUser>>::new();
    for agent in templates {
        let display = agent.label();
        for skill in parse_configured_ids(agent.skills.as_deref()) {
            users.entry(skill).or_default().push(SkillUser {
                id: agent.id.clone(),
                name: display.clone(),
            });
        }
    }
    Ok(users)
}

pub(crate) fn list_skill_catalog(state: &AppState) -> Result<SkillCatalogResponse> {
    let engine = state.engine_opt();
    let config = state.config();
    let skills = match engine.as_ref() {
        Some(engine) => engine.list_skills()?,
        None => offline_skill_manager(state).list()?,
    };
    let mut items: Vec<_> = skills
        .into_iter()
        .filter(|skill| !config.capabilities.disabled_skills.contains(&skill.name))
        .map(|skill| SelectableSkill {
            name: skill.name,
            description: skill.description,
            enabled: true,
            playbook: skill.playbook,
        })
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(SkillCatalogResponse { items })
}

pub(crate) async fn list_skills_detailed(state: &AppState) -> Result<SkillsListResponse> {
    let engine = state.engine_opt();
    let config = state.config();
    let mut users = skill_users_map(state).await?;
    let offline_mgr = engine.is_none().then(|| offline_skill_manager(state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline_mgr.as_ref())
        .expect("skill manager available");
    let mut items = skill_mgr
        .list()?
        .into_iter()
        .map(|skill| {
            let used_by = users.remove(&skill.name).unwrap_or_default();
            map_skill(config.as_ref(), skill, used_by)
        })
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(SkillsListResponse { items })
}

pub(crate) async fn upsert_user_skill(
    state: &AppState,
    payload: UpsertSkillRequest,
) -> Result<SkillRecord> {
    if is_built_in_skill_name(&payload.name) {
        return Err(AppError::Validation(format!(
            "cannot modify built-in skill {:?}",
            payload.name
        )));
    }
    let config = state.config();
    let skill = Skill {
        name: payload.name,
        description: payload.description,
        instructions: payload.instructions,
        tools: payload.tools,
        metadata: Default::default(),
        license: None,
        compatibility: None,
        playbook: None,
    };
    match state.engine_opt() {
        Some(engine) => {
            engine.save_skill(&skill)?;
        }
        None => {
            offline_skill_manager(state).save(&skill)?;
        }
    }
    let used_by = skill_users_map(state)
        .await?
        .remove(&skill.name)
        .unwrap_or_default();
    Ok(map_skill(config.as_ref(), skill, used_by))
}

pub(crate) fn delete_user_skill(state: &AppState, name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(AppError::Validation("invalid skill name".to_owned()));
    }
    if is_built_in_skill_name(name) {
        return Err(AppError::Validation(format!(
            "cannot delete built-in skill {:?}",
            name
        )));
    }
    match state.engine_opt() {
        Some(engine) => engine.delete_skill(name)?,
        None => offline_skill_manager(state).delete(name)?,
    }
    Ok(())
}

fn map_skill(config: &AppConfig, skill: Skill, used_by: Vec<SkillUser>) -> SkillRecord {
    let is_built_in = is_built_in_skill_name(&skill.name);
    let path = config
        .data_dir
        .join("skills")
        .join(&skill.name)
        .join("SKILL.md")
        .display()
        .to_string();
    SkillRecord {
        enabled: !config.capabilities.disabled_skills.contains(&skill.name),
        path,
        name: skill.name,
        description: skill.description,
        instructions: skill.instructions,
        tools: skill.tools.unwrap_or_default(),
        is_built_in,
        used_by,
        playbook: skill.playbook,
    }
}

pub(crate) async fn validate_assigned_agent(state: &AppState, raw: &str) -> Result<String> {
    let agent = normalize_agent_name(raw);
    rushdino_common::bot_identity::resolve(&state.pool(), &agent)
        .await
        .map_err(|e| match e {
            AppError::NotFound(_) => AppError::Validation(format!("unknown agent: {agent}")),
            error => error,
        })
}

pub(crate) async fn decorate_board_tasks(
    pool: &sqlx::SqlitePool,
    store: &BotTaskStore,
    items: &mut [Value],
) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    rushdino_agent::task_waits::decorate(pool, items).await?;
    decorate_origins(pool, items).await?;
    decorate_evidence(pool, items).await?;
    let summaries = match items {
        [card] => store.comment_summaries_for(card["id"].as_str()).await?,
        _ => store.comment_summaries().await?,
    };
    decorate_comment_summaries(items, &summaries);
    Ok(())
}

/// Resolve names only for operator responses. json_each retains each card's array
/// index, so filtered lists need neither a second lookup nor a fixed bind limit.
async fn decorate_origins(pool: &sqlx::SqlitePool, items: &mut [Value]) -> Result<()> {
    // Use the response's normalized labels, even if a concurrent edit changes them.
    let cards: Vec<_> = items
        .iter()
        .map(|item| (&item["id"], &item["labels"]))
        .collect();
    let rows = sqlx::query(
        "SELECT card.key AS idx, CASE g.kind WHEN 'group' THEN g.id END AS originGroupId,
                CASE g.kind WHEN 'group' THEN g.title END AS groupName,
                s.id AS spaceId, s.name AS spaceName
         FROM json_each(?) card
         JOIN bot_tasks t ON t.id = json_extract(card.value, '$[0]')
         LEFT JOIN group_chats g ON g.id = t.origin_group_id
         LEFT JOIN spaces s ON s.id = COALESCE((
             SELECT f.space_id
             FROM json_each(card.value, '$[1]') label
             JOIN space_files f ON f.id = substr(label.value, length('space-file:') + 1)
             WHERE label.value GLOB 'space-file:*'
             ORDER BY label.key LIMIT 1
         ), g.space_id)
         WHERE g.id IS NOT NULL OR s.id IS NOT NULL",
    )
    .bind(json!(cards).to_string())
    .fetch_all(pool)
    .await?;
    for row in rows {
        let item = &mut items[row.try_get::<i64, _>("idx")? as usize];
        for field in ["originGroupId", "groupName", "spaceId", "spaceName"] {
            if let Some(value) = row.try_get::<Option<String>, _>(field)? {
                item[field] = Value::String(value);
            }
        }
    }
    Ok(())
}

fn decorate_comment_summaries(
    items: &mut [Value],
    summaries: &HashMap<String, TaskCommentSummary>,
) {
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let summary = summaries.get(id);
        obj.insert(
            "commentCount".to_owned(),
            json!(summary.map_or(0, |s| s.comment_count)),
        );
        obj.insert(
            "needsOperatorReply".to_owned(),
            json!(summary.is_some_and(|s| s.needs_operator_reply)),
        );
    }
}

async fn decorate_evidence(pool: &sqlx::SqlitePool, cards: &mut [Value]) -> Result<()> {
    let ids: Vec<_> = cards.iter().map(|v| &v["id"]).collect();
    let rows = sqlx::query(
        "SELECT k.key AS idx, e.summary, e.urls_json, e.merged_json, c.confirmed_by, c.confirmed_at
         FROM json_each(?) k
         LEFT JOIN task_evidence e ON e.task_id = k.value
         LEFT JOIN bot_task_confirmations c ON c.task_id = k.value
         WHERE e.task_id IS NOT NULL OR c.confirmed_by IS NOT NULL",
    )
    .bind(json!(ids).to_string())
    .fetch_all(pool)
    .await?;
    for row in rows {
        let card = &mut cards[row.try_get::<i64, _>("idx")? as usize];
        for (field, col) in [
            ("summary", "summary"),
            ("confirmedBy", "confirmed_by"),
            ("confirmedAt", "confirmed_at"),
        ] {
            if let Some(val) = row.try_get::<Option<String>, _>(col)? {
                card[field] = json!(val);
            }
        }
        for (field, col) in [("evidence", "urls_json"), ("mergedPrs", "merged_json")] {
            if let Some(raw) = row.try_get::<Option<String>, _>(col)? {
                card[field] =
                    serde_json::from_str(&raw).map_err(|e| AppError::Agent(e.to_string()))?;
            }
        }
    }
    Ok(())
}

pub(crate) async fn dispatch_board_task(
    state: &AppState,
    task_id: &str,
    requested_agent_id: Option<&str>,
) -> Result<Value> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(task_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let target_agent = requested_agent_id
        .map(normalize_agent_name)
        .filter(|s| !s.is_empty())
        .or_else(|| task.assigned_agent.clone())
        .ok_or_else(|| AppError::Validation("choose an assigned bot before dispatching".into()))?;

    let target_agent = rushdino_common::bot_identity::resolve(&state.pool(), &target_agent).await?;
    let prompt = rushdino_agent::team_board::task_brief(&task);
    rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool())
        .reset_autopull_streak(&target_agent)
        .await?;

    let message_id = if let Some(engine) = state.engine_opt() {
        let record = engine
            .dispatch_board_task(
                &task.id,
                AssignWorkInput {
                    agent_id: target_agent.clone(),
                    message: prompt,
                },
            )
            .await?;
        record.assignment_id
    } else {
        let manager = offline_agent_manager(&state.runtime).await?;
        let teammate = manager
            .get(&target_agent)
            .ok_or_else(|| AppError::Validation(format!("unknown agent: {target_agent}")))?;
        let messages = AgentMessageStore::new(state.pool());
        let delivered = messages
            .send_board_task(
                &task.id,
                SendMessageOptions {
                    from: rushdino_agent::team_board::BOARD_SENDER.to_owned(),
                    to: target_agent.clone(),
                    content: prompt,
                    state: if teammate.inbox_enabled {
                        AgentMessageState::Pending
                    } else {
                        AgentMessageState::Processed
                    },
                    kind: Some("assignment".to_owned()),
                    ..Default::default()
                },
            )
            .await?;
        delivered.id
    };

    let updated = store
        .get(&task.id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let overlaps = rushdino_agent::team_board::flag_overlaps(
        state.pool(),
        &AgentMessageStore::new(state.pool()),
        &updated,
    )
    .await
    .unwrap_or_default();
    Ok(json!({
        "task": updated,
        "messageId": message_id,
        "possibleOverlaps": overlaps,
    }))
}

pub(crate) async fn post_board_comment(
    state: &AppState,
    task_id: &str,
    body: &str,
    reply_to_note_id: Option<&str>,
) -> Result<rushdino_agent::BotTaskNote> {
    let store = BotTaskStore::new(state.pool());
    let task = store
        .get(task_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown task: {task_id}")))?;
    let reply_to = reply_to_note_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let parent_author = match reply_to.as_deref() {
        Some(parent_id) => Some(
            store
                .get_note(&task.id, parent_id)
                .await?
                .ok_or_else(|| {
                    AppError::Validation(format!("unknown parent comment: {parent_id}"))
                })?
                .author,
        ),
        None => None,
    };
    let mentions =
        rushdino_agent::team_board::parse_comment_mentions(state.pool().as_ref(), body).await?;
    let note = store
        .add_note_detailed(
            &task.id,
            rushdino_agent::team_ops::OPERATOR_ID,
            body,
            "comment",
            reply_to.as_deref(),
            mentions.clone(),
        )
        .await?;
    let (mut targets, mut should_reopen) = rushdino_agent::team_board::resolve_comment_wake_targets(
        &task,
        rushdino_agent::team_ops::OPERATOR_ID,
        &mentions,
        parent_author.as_deref(),
    );
    // An armed trigger owns the assignee wake. Switching status here would
    // cancel the wait, even when the comment was for someone else.
    if let Some(owner) = rushdino_agent::task_waits::note_resume_owner(&state.pool(), &note).await?
    {
        targets.retain(|id| id != &owner);
        should_reopen = false;
    }
    if should_reopen {
        let _ = store
            .update(
                &task.id,
                UpdateBotTaskInput {
                    status: Some("in_progress".to_owned()),
                    ..Default::default()
                },
            )
            .await?;
    }
    if !targets.is_empty() {
        let hierarchy = rushdino_agent::team_hierarchy::HierarchyStore::new(state.pool());
        let engine = state.engine_opt();
        for target in targets {
            let Ok(target_agent) =
                rushdino_common::bot_identity::resolve(state.pool().as_ref(), &target).await
            else {
                continue;
            };
            let is_assignee = task.assigned_agent.as_deref() == Some(target_agent.as_str());
            if is_assignee {
                hierarchy.reset_autopull_streak(&target_agent).await?;
            }
            let reopen_here = should_reopen && is_assignee;
            let brief = rushdino_agent::team_board::comment_wake_brief(
                state.pool().as_ref(),
                &task,
                &target_agent,
                "You",
                &note.body,
            )
            .await?;
            if let Some(engine) = engine.as_ref() {
                engine
                    .wake_bot_for_board_comment(&task.id, &target_agent, &brief, reopen_here)
                    .await?;
            } else {
                let manager = offline_agent_manager(&state.runtime).await?;
                let Some(teammate) = manager.get(&target_agent) else {
                    continue;
                };
                let messages = AgentMessageStore::new(state.pool());
                let options = SendMessageOptions {
                    from: rushdino_agent::team_board::BOARD_SENDER.to_owned(),
                    to: target_agent,
                    content: brief.clone(),
                    state: if teammate.is_main || teammate.inbox_enabled {
                        AgentMessageState::Pending
                    } else {
                        AgentMessageState::Processed
                    },
                    kind: Some("handoff".to_owned()),
                    ..Default::default()
                };
                if reopen_here {
                    let _ = messages.send_board_task(&task.id, options).await?;
                } else {
                    let _ = messages.send_structured(options).await?;
                }
            }
        }
    }
    Ok(note)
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

pub(crate) async fn list_loops(state: &AppState, agent_id: Option<&str>) -> Result<Vec<AgentLoop>> {
    let filter = optional_bot_filter(state, agent_id).await?;
    let agent_id = filter.as_deref();
    match state.engine_opt() {
        Some(engine) => engine.list_agent_loops(agent_id).await,
        None => AgentLoopStore::new(state.pool()).list(agent_id).await,
    }
}

pub(crate) async fn get_loop(state: &AppState, id: &str) -> Result<AgentLoop> {
    AgentLoopStore::new(state.pool())
        .get(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown agent loop: {id}")))
}

fn validate_playbook_skill(state: &AppState, skill_name: Option<&str>) -> Result<()> {
    let Some(name) = skill_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    rushdino_common::skill_format::validate_name(name)?;
    let engine = state.engine_opt();
    let offline = engine.is_none().then(|| offline_skill_manager(state));
    let skill_mgr = engine
        .as_ref()
        .map(|e| e.skill_manager())
        .or(offline.as_ref())
        .expect("skill manager available");
    skill_mgr.snapshot(name).map_err(|err| {
        AppError::Validation(format!(
            "playbook skill `{name}` is unavailable or disabled: {err}"
        ))
    })?;
    Ok(())
}

pub(crate) async fn create_loop(
    state: &AppState,
    input: CreateAgentLoopInput,
) -> Result<AgentLoop> {
    validate_playbook_skill(state, input.skill_name.as_deref())?;
    match state.engine_opt() {
        Some(engine) => engine.create_agent_loop(input).await,
        None => {
            let manager = offline_agent_manager(&state.runtime).await?;
            AgentLoopStore::new(state.pool())
                .with_safety(state.runtime.safety().clone())
                .create(&manager, input, chrono::Utc::now())
                .await
        }
    }
}

pub(crate) async fn update_loop(
    state: &AppState,
    id: &str,
    input: UpdateAgentLoopInput,
) -> Result<AgentLoop> {
    if let Some(Some(name)) = &input.skill_name {
        validate_playbook_skill(state, Some(name))?;
    }
    match state.engine_opt() {
        Some(engine) => engine.update_agent_loop(id, input).await,
        None => {
            AgentLoopStore::new(state.pool())
                .with_safety(state.runtime.safety().clone())
                .update(id, input, chrono::Utc::now())
                .await
        }
    }
}

pub(crate) async fn delete_loop(state: &AppState, id: &str) -> Result<()> {
    match state.engine_opt() {
        Some(engine) => engine.delete_agent_loop(id).await,
        None => AgentLoopStore::new(state.pool()).delete(id).await,
    }
}

pub(crate) async fn list_loop_runs(
    state: &AppState,
    id: &str,
    limit: i64,
) -> Result<Vec<AgentLoopRun>> {
    match state.engine_opt() {
        Some(engine) => engine.list_agent_loop_runs(id, limit).await,
        None => AgentLoopStore::new(state.pool()).list_runs(id, limit).await,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn list_team_activity(
    state: &AppState,
    limit: i64,
    before: Option<(&str, &str)>,
    agent: Option<&str>,
    state_filter: Option<AgentMessageState>,
    since: Option<&str>,
    until: Option<&str>,
    kind_filter: Option<&str>,
    mission_filter: Option<&str>,
    exclude_root_source: Option<&str>,
) -> Result<Vec<AgentMessage>> {
    let filter = optional_bot_filter(state, agent).await?;
    let agent = filter.as_deref();
    match state.engine_opt() {
        Some(engine) => {
            engine
                .list_team_activity_messages_filtered(
                    limit,
                    before,
                    agent,
                    state_filter,
                    since,
                    until,
                    kind_filter,
                    mission_filter,
                    exclude_root_source,
                )
                .await
        }
        None => {
            AgentMessageStore::new(state.pool())
                .list_page_filtered(
                    limit,
                    before,
                    agent,
                    state_filter,
                    since,
                    until,
                    kind_filter,
                    mission_filter,
                    exclude_root_source,
                )
                .await
        }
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
            FROM agent_messages m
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
                    SELECT 1 FROM agent_messages parent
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
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, reply_to_message_id, created_at) \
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
