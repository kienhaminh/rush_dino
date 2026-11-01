use std::fs;

use axum::{
    extract::Path,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use rushdino_agent::safety::ItemKind;
use rushdino_common::{AppError, Result};

use super::{
    agent_runtime_view::{self, AgentSkillRecord, AgentToolSection},
    agent_view::{agent_definition_path, agent_to_list_item, agent_workspace, project_owner},
};
use crate::state::AppState;

pub use super::agent_view::AgentListItem;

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
    let engine = state.engine()?;
    let config = state.config();
    let mut items = engine.list_agent_templates();
    items.sort_by(|a, b| a.name.cmp(&b.name));

    let agents_dir = config.data_dir.join("agents");
    let mut health = state
        .orchestration
        .safety
        .auto_pause
        .health_map(ItemKind::Agent)
        .await?;
    let mut mapped = items
        .into_iter()
        .map(|agent| {
            let workspace = agent_workspace(&agents_dir, &agent.name);
            let agent_health = health.remove(&agent.name).unwrap_or_default();
            let choice = engine.resolve_agent_model(&agent);
            AgentListItem {
                health: agent_health,
                resolved_model: Some(choice.model),
                model_source: Some(choice.source),
                ..agent_to_list_item(agent, workspace)
            }
        })
        .collect::<Vec<_>>();
    for agent in &mut mapped {
        project_owner(agent, state.pool().as_ref()).await?;
    }

    Ok(Json(serde_json::json!({ "items": mapped })))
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
    let auto_pause = &state.orchestration.safety.auto_pause;
    auto_pause.reset(ItemKind::Agent, &id).await?;
    let workspace = agent_workspace(&state.config().data_dir.join("agents"), &id);
    let choice = engine.resolve_agent_model(&agent);
    let mut item = AgentListItem {
        health: auto_pause.health(ItemKind::Agent, &id).await?,
        resolved_model: Some(choice.model),
        model_source: Some(choice.source),
        ..agent_to_list_item(agent, workspace)
    };
    project_owner(&mut item, state.pool().as_ref()).await?;
    Ok(Json(item))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    let engine = state.engine()?;
    let config = state.config();
    if !is_valid_agent_id(&id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    let agent = engine
        .get_agent_template(&id)
        .ok_or_else(|| AppError::Validation(format!("unknown agent: {id}")))?;

    let agents_dir = config.data_dir.join("agents");
    let file = read_agent_file_record(&agents_dir, &id);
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

    let tool_sections = agent_runtime_view::tool_sections(&engine, &id, &agent).await?;
    let skills = agent_runtime_view::skills(&engine, &agent);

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

    let agents_dir = config.data_dir.join("agents");

    // Determine path based on if it's the core agent definition or a workspace file
    let path = if is_agent_definition_file(&file_name, &agent_id) {
        agent_definition_path(&agents_dir, &agent_id)
    } else {
        let workspace_dir = agents_dir.join(&agent_id);
        fs::create_dir_all(&workspace_dir)
            .map_err(|e| AppError::Agent(format!("failed to create workspace dir: {e}")))?;
        workspace_dir.join(&file_name)
    };

    fs::write(&path, &payload.content)
        .map_err(|e| AppError::Agent(format!("failed to write file: {e}")))?;

    let record = if is_agent_definition_file(&file_name, &agent_id) {
        read_agent_file_record(&agents_dir, &agent_id)
    } else {
        read_workspace_file_record(&agents_dir, &agent_id, &file_name)
    };

    Ok(Json(record))
}

/// The agent's Lottie avatar, as the `avatar` skill saved it at `avatars/<id>.lottie.json` in the
/// agent's workspace. An agent that has none answers 404.
pub async fn get_agent_avatar(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Response> {
    if !is_valid_agent_id(&id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let path = state
        .config()
        .data_dir
        .join("agents")
        .join(&id)
        .join("avatars")
        .join(format!("{id}.lottie.json"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::NotFound(format!("agent {id} has no avatar")))
        }
        Err(error) => Err(AppError::Agent(format!(
            "failed to read the avatar: {error}"
        ))),
    }
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    if !is_valid_agent_id(&agent_id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    engine.delete_agent_template(&agent_id).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": agent_id })))
}

fn is_valid_agent_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains('/') && !id.contains('\\')
}

fn is_agent_definition_file(file_name: &str, agent_id: &str) -> bool {
    file_name == format!("{agent_id}.md") || file_name == format!("{agent_id}.toml")
}

fn read_agent_file_record(agents_dir: &std::path::Path, agent_id: &str) -> AgentFileRecord {
    let path = agent_definition_path(agents_dir, agent_id);
    let path_display = path.display().to_string();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{agent_id}.md"));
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
                name: file_name,
                path: path_display,
                size,
                updated_at,
                missing: false,
                content,
            }
        }
        Err(_) => AgentFileRecord {
            name: file_name,
            path: path_display,
            size: "0 B".to_owned(),
            updated_at: "missing".to_owned(),
            missing: true,
            content: String::new(),
        },
    }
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
