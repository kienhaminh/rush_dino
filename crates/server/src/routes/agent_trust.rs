use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::team_ops::normalize_agent_name;
use rushdino_common::{AppError, Result};
use rushdino_security::guardrail::types::{ActionCategory, TrustLevel};

use crate::routes::agents::humanize_agent_name;
use crate::state::AppState;

const MAIN: &str = "main";

pub async fn list_trust(State(state): State<AppState>) -> Result<Json<Value>> {
    let engine = state.engine()?;
    let mut agents = engine.list_agent_templates();
    agents.sort_by(|a, b| a.name.cmp(&b.name));
    let mut items = vec![row(&state, MAIN, "Main", None).await?];
    for agent in agents {
        let name = humanize_agent_name(&agent.name);
        items.push(row(&state, &agent.name, &name, agent.icon.as_deref()).await?);
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
pub struct SetTrust {
    category: String,
    level: u8,
}

pub async fn set_trust(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(body): Json<SetTrust>,
) -> Result<Json<Value>> {
    let engine = state.engine()?;
    let agent = normalize_agent_name(&id);
    let known = agent == MAIN || engine.get_agent_template(&agent).is_some();
    if !known {
        return Err(AppError::NotFound(format!("unknown agent: {id}")));
    }
    let category = match body.category.as_str() {
        "shell" => ActionCategory::Bash,
        "files" => ActionCategory::FsWrite,
        other => {
            return Err(AppError::Validation(format!(
                "category must be shell or files, not {other:?}"
            )))
        }
    };
    let level = match body.level {
        0 => TrustLevel::Untrusted,
        1 => TrustLevel::Supervised,
        2 => TrustLevel::Trusted,
        other => {
            return Err(AppError::Validation(format!(
                "level must be 0, 1 or 2, not {other}"
            )))
        }
    };
    engine.trust().set_level(&agent, category, level).await?;
    let name = if agent == MAIN {
        "Main".to_owned()
    } else {
        humanize_agent_name(&agent)
    };
    Ok(Json(row(&state, &agent, &name, None).await?))
}

async fn row(state: &AppState, agent: &str, name: &str, emoji: Option<&str>) -> Result<Value> {
    let engine = state.engine()?;
    let trust = engine.trust();
    Ok(json!({
        "agentId": agent,
        "name": name,
        "emoji": emoji,
        "shell": trust.level(agent, ActionCategory::Bash).await? as u8,
        "files": trust.level(agent, ActionCategory::FsWrite).await? as u8,
    }))
}
