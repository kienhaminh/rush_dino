use axum::{extract::Path, extract::State, Json};
use serde::Serialize;

use rushdino_agent::safety::ItemKind;
use rushdino_common::{AppError, Result};

use super::agent_runtime_view::{self, AgentSkillRecord, AgentToolSection};
use crate::{
    agent_workspace_service::{
        agent_to_list_item, agent_workspace, format_bytes, is_agent_definition_file,
        is_valid_agent_id, offline_agent_manager, read_agent_memory, read_workspace_file_record,
        undo_agent_memory, write_agent_memory, write_workspace_file_record, AgentFileRecord,
        AgentListItem, AgentMemoryResponse,
    },
    state::AppState,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeResponse {
    pub files: Vec<AgentFileRecord>,
    pub tools_profile: String,
    pub tool_sections: Vec<AgentToolSection>,
    pub skills: Vec<AgentSkillRecord>,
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

    Ok(Json(write_workspace_file_record(
        &agents_dir,
        &agent_id,
        &file_name,
        &payload.content,
    )?))
}

#[derive(Debug, serde::Deserialize)]
pub struct AgentMemoryPayload {
    pub content: String,
}

pub async fn get_agent_memory(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentMemoryResponse>> {
    Ok(Json(read_agent_memory(&state, &agent_id).await?))
}

pub async fn put_agent_memory(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AgentMemoryPayload>,
) -> Result<Json<AgentMemoryResponse>> {
    Ok(Json(
        write_agent_memory(&state, &agent_id, &payload.content).await?,
    ))
}

pub async fn undo_agent_memory_route(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentMemoryResponse>> {
    Ok(Json(undo_agent_memory(&state, &agent_id).await?))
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
