use std::fs;

use axum::{extract::Path, extract::State, Json};
use chrono::{DateTime, Utc};
use serde::Serialize;

use rushdino_agent::{safety::ItemKind, AgentManager};
use rushdino_common::{AppError, Result};

use super::{
    agent_runtime_view::{self, AgentSkillRecord, AgentToolSection},
    agent_view::{agent_to_list_item, agent_workspace},
};
use crate::state::AppState;

pub use super::agent_view::AgentListItem;

pub(crate) async fn offline_agent_manager(state: &AppState) -> Result<AgentManager> {
    let manager = AgentManager::with_pool(state.pool(), state.config().data_dir.join("agents"));
    manager.hydrate().await?;
    if let Some(spaces) = state.runtime.spaces() {
        manager.set_space_teammates(spaces.active_teammates());
    }
    Ok(manager)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeResponse {
    pub files: Vec<AgentFileRecord>,
    pub tools_profile: String,
    pub tool_sections: Vec<AgentToolSection>,
    pub skills: Vec<AgentSkillRecord>,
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

pub async fn list_agents(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let engine = state.engine_opt();
    let config = state.config();
    let offline_manager = match engine.as_ref() {
        Some(_) => None,
        None => Some(offline_agent_manager(&state).await?),
    };
    let mut items = match engine.as_ref() {
        Some(engine) => engine.list_agent_templates(),
        None => rushdino_agent::list_teammates(
            offline_manager
                .as_ref()
                .expect("offline manager constructed when engine is absent"),
        ),
    };
    items.sort_by(|a, b| a.name.cmp(&b.name));

    let agents_dir = config.data_dir.join("agents");
    let agent_ids: Vec<String> = items.iter().map(|agent| agent.name.clone()).collect();
    let pending_inputs = state.input_gate.list_pending().await;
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
    let mapped = items
        .into_iter()
        .map(|agent| {
            let workspace = agent_workspace(&agents_dir, &agent.name);
            let status = statuses.remove(&agent.name).unwrap_or_default();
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
                pending_inbox_count: status.pending_inbox_count,
                pending_approval_count: status.pending_approval_count,
                last_completed_at: status.last_completed_at,
                health: status.health,
                resolved_model,
                model_source,
                ..agent_to_list_item(agent, workspace)
            }
        })
        .collect::<Vec<_>>();

    Ok(Json(serde_json::json!({ "items": mapped })))
}

/// GET /api/agents/main — return the primary `main` (`Dino`) bot from SQLite `bots`.
pub async fn get_main_agent(State(state): State<AppState>) -> Result<Json<AgentListItem>> {
    let engine = state.engine_opt();
    let config = state.config();
    let template = match engine.as_ref() {
        Some(engine) => engine.agent_manager().get_main(),
        None => offline_agent_manager(&state).await?.get_main(),
    };
    let workspace = agent_workspace(&config.data_dir.join("agents"), &template.name);
    let pending_inputs = state.input_gate.list_pending().await;
    let status = match engine.as_ref() {
        Some(engine) => engine
            .derive_agent_statuses(std::slice::from_ref(&template.name), &pending_inputs)
            .await?
            .remove(&template.name)
            .unwrap_or_default(),
        None => rushdino_agent::derive_agent_statuses(
            state.pool().as_ref(),
            state.runtime.safety().auto_pause.as_ref(),
            &pending_inputs,
            std::slice::from_ref(&template.name),
        )
        .await?
        .remove(&template.name)
        .unwrap_or_default(),
    };
    let (resolved_model, model_source) = match (&template.profile_id, &template.model) {
        (Some(pid), Some(m)) if !pid.trim().is_empty() && !m.trim().is_empty() => {
            (Some(m.clone()), Some("pinned"))
        }
        _ => match engine.as_ref() {
            Some(engine) => {
                let choice = engine.resolve_agent_model(&template);
                (Some(choice.model), Some(choice.source))
            }
            None => (
                template.model.clone(),
                template.model.as_ref().map(|_| "pinned"),
            ),
        },
    };
    Ok(Json(AgentListItem {
        mood: status.mood,
        active_task: status.active_task,
        pending_inbox_count: status.pending_inbox_count,
        pending_approval_count: status.pending_approval_count,
        last_completed_at: status.last_completed_at,
        health: status.health,
        resolved_model,
        model_source,
        ..agent_to_list_item(template, workspace)
    }))
}

/// Clears an auto-pause and the Agent's consecutive-failure count.
pub async fn resume_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    let engine = state.engine()?;
    let agent = engine
        .get_agent_template(&id)
        .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    let auto_pause = &state.runtime.safety().auto_pause;
    auto_pause.reset(ItemKind::Agent, &id).await?;
    let workspace = agent_workspace(&state.config().data_dir.join("agents"), &id);
    let choice = engine.resolve_agent_model(&agent);
    let pending_inputs = state.input_gate.list_pending().await;
    let status = engine
        .derive_agent_statuses(std::slice::from_ref(&id), &pending_inputs)
        .await?
        .remove(&id)
        .unwrap_or_default();
    let item = AgentListItem {
        mood: status.mood,
        active_task: status.active_task,
        pending_inbox_count: status.pending_inbox_count,
        pending_approval_count: status.pending_approval_count,
        last_completed_at: status.last_completed_at,
        health: status.health,
        resolved_model: Some(choice.model),
        model_source: Some(choice.source),
        ..agent_to_list_item(agent, workspace)
    };
    Ok(Json(item))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    let engine = state.engine_opt();
    let config = state.config();
    if !is_valid_agent_id(&id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    let agent = match engine.as_ref() {
        Some(engine) => engine.get_agent_template(&id),
        None => offline_agent_manager(&state).await?.get(&id),
    }
    .ok_or_else(|| AppError::Validation(format!("unknown agent: {id}")))?;

    let agents_dir = config.data_dir.join("agents");
    let file = AgentFileRecord {
        name: "instructions.md".to_owned(),
        path: match agent.space_owner.as_deref() {
            Some(owner) => format!("space:{owner}"),
            None => format!("db:bots/{id}"),
        },
        size: format_bytes(agent.system_prompt.len() as u64),
        updated_at: if agent.space_owner.is_some() {
            "Space-managed".to_owned()
        } else {
            "Database".to_owned()
        },
        missing: false,
        content: agent.system_prompt.clone(),
    };
    let mut files = vec![file];

    // Add workspace files
    for ws_file in [
        "SOUL.md",
        "AGENTS.md",
        "USER.md",
        "IDENTITY.md",
        "TOOLS.md",
        "HEARTBEAT.md",
    ] {
        files.push(read_workspace_file_record(&agents_dir, &id, ws_file));
    }

    let (tool_sections, skills) = match engine.as_ref() {
        Some(engine) => (
            agent_runtime_view::tool_sections(engine, &agent).await?,
            agent_runtime_view::skills(engine, &agent),
        ),
        None => (Vec::new(), Vec::new()),
    };

    Ok(Json(AgentRuntimeResponse {
        files,
        tools_profile: "runtime".to_owned(),
        tool_sections,
        skills,
    }))
}

#[derive(Debug, serde::Deserialize)]
pub struct UpdateAgentFileRequest {
    pub content: String,
}

pub async fn update_agent_file(
    Path((agent_id, file_name)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentFileRequest>,
) -> Result<Json<AgentFileRecord>> {
    let config = state.config();
    if !is_valid_agent_id(&agent_id)
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.is_empty()
    {
        return Err(AppError::Validation(
            "invalid agent id or filename".to_owned(),
        ));
    }

    if let Some(owner) = state
        .engine_opt()
        .and_then(|engine| engine.get_agent_template(&agent_id))
        .and_then(|agent| agent.space_owner)
    {
        return Err(AppError::Refused {
            kind: rushdino_common::error::RefusalKind::Conflict,
            code: "space_owned",
            message: format!(
                "teammate `{agent_id}` is owned by space `{owner}` and cannot be edited"
            ),
        });
    }

    let agents_dir = config.data_dir.join("agents");

    if is_agent_definition_file(&file_name, &agent_id) {
        let updated = match state.engine_opt() {
            Some(engine) => {
                let existing = engine
                    .get_agent_template(&agent_id)
                    .ok_or_else(|| AppError::Validation(format!("unknown agent: {agent_id}")))?;
                engine
                    .persist_teammate(rushdino_agent::PersistTeammateInput {
                        name: agent_id.clone(),
                        display_name: existing.display_name,
                        description: Some(existing.description),
                        system_prompt: payload.content,
                        ..Default::default()
                    })
                    .await?
            }
            None => {
                let offline = offline_agent_manager(&state).await?;
                let existing = offline
                    .get(&agent_id)
                    .ok_or_else(|| AppError::Validation(format!("unknown agent: {agent_id}")))?;
                rushdino_agent::persist_teammate_async(
                    &offline,
                    rushdino_agent::PersistTeammateInput {
                        name: agent_id.clone(),
                        display_name: existing.display_name,
                        description: Some(existing.description),
                        system_prompt: payload.content,
                        ..Default::default()
                    },
                )
                .await?
            }
        };
        return Ok(Json(AgentFileRecord {
            name: file_name,
            path: format!("db:bots/{agent_id}"),
            size: format_bytes(updated.system_prompt.len() as u64),
            updated_at: "Database".to_owned(),
            missing: false,
            content: updated.system_prompt,
        }));
    }

    let workspace_dir = agents_dir.join(&agent_id);
    fs::create_dir_all(&workspace_dir)
        .map_err(|e| AppError::Agent(format!("failed to create workspace dir: {e}")))?;
    let path = workspace_dir.join(&file_name);

    fs::write(&path, &payload.content)
        .map_err(|e| AppError::Agent(format!("failed to write file: {e}")))?;

    Ok(Json(read_workspace_file_record(
        &agents_dir,
        &agent_id,
        &file_name,
    )))
}

#[derive(Debug, serde::Deserialize)]
pub struct AgentMemoryPayload {
    pub content: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemoryResponse {
    pub agent_id: String,
    pub path: String,
    pub content: String,
}

async fn ensure_peer_bot_exists(state: &AppState, agent_id: &str) -> Result<()> {
    if !is_valid_agent_id(agent_id) || agent_id == rushdino_agent::agent_manager::MAIN_BOT_ID {
        return Err(AppError::Validation(
            "per-bot scoped memory only applies to peer bots".to_owned(),
        ));
    }
    let exists = match state.engine_opt() {
        Some(engine) => engine.agent_manager().get(agent_id).is_some(),
        None => offline_agent_manager(state).await?.get(agent_id).is_some(),
    };
    if !exists {
        return Err(AppError::NotFound(format!("unknown agent: {agent_id}")));
    }
    Ok(())
}

pub async fn get_agent_memory(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentMemoryResponse>> {
    ensure_peer_bot_exists(&state, &agent_id).await?;
    let store = rushdino_agent::agent_task_memory::AgentTaskMemory::new(
        state.config().data_dir.clone(),
    );
    let path = store.bot_memory_path(&agent_id);
    let content = fs::read_to_string(&path).unwrap_or_default();
    Ok(Json(AgentMemoryResponse {
        agent_id,
        path: path.display().to_string(),
        content,
    }))
}

pub async fn put_agent_memory(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AgentMemoryPayload>,
) -> Result<Json<AgentMemoryResponse>> {
    ensure_peer_bot_exists(&state, &agent_id).await?;
    let store = rushdino_agent::agent_task_memory::AgentTaskMemory::new(
        state.config().data_dir.clone(),
    );
    store.save_bot_memory(&agent_id, &payload.content)?;
    let path = store.bot_memory_path(&agent_id);
    Ok(Json(AgentMemoryResponse {
        agent_id,
        path: path.display().to_string(),
        content: payload.content,
    }))
}

pub async fn delete_main_agent(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    delete_agent(Path(rushdino_agent::agent_manager::MAIN_BOT_ID.to_owned()), State(state)).await
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    if !is_valid_agent_id(&agent_id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    match state.engine_opt() {
        Some(engine) => engine.delete_agent_template(&agent_id).await?,
        None => offline_agent_manager(&state).await?.delete_bot(&agent_id).await?,
    }
    if let Err(error) = state.telegram.cleanup_deleted_bot(&state, &agent_id).await {
        tracing::warn!(agent_id = %agent_id, %error, "failed to clean up deleted bot Telegram token");
    }
    Ok(Json(serde_json::json!({ "deleted": true, "id": agent_id })))
}

fn is_valid_agent_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains('/') && !id.contains('\\')
}

fn is_agent_definition_file(file_name: &str, agent_id: &str) -> bool {
    file_name == "instructions.md"
        || file_name == format!("{agent_id}.md")
        || file_name == format!("{agent_id}.toml")
}

fn read_workspace_file_record(
    agents_dir: &std::path::Path,
    agent_id: &str,
    file_name: &str,
) -> AgentFileRecord {
    let workspace_dir = agents_dir.join(agent_id);
    let path = workspace_dir.join(file_name);
    let path_display = path.display().to_string();
    match fs::read_to_string(&path) {
        Ok(content) => {
            let size = fs::metadata(&path)
                .map(|m| format_bytes(m.len()))
                .unwrap_or_else(|_| "-".to_owned());
            let updated_at = fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|modified| DateTime::<Utc>::from(modified).to_rfc3339())
                .unwrap_or_else(|| "-".to_owned());
            AgentFileRecord {
                name: file_name.to_owned(),
                path: path_display,
                size,
                updated_at,
                missing: false,
                content,
            }
        }
        Err(_) => AgentFileRecord {
            name: file_name.to_owned(),
            path: path_display,
            size: "0 B".to_owned(),
            updated_at: "missing".to_owned(),
            missing: true,
            content: String::new(),
        },
    }
}

fn format_bytes(bytes: u64) -> String {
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
