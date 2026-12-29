//! Operator CRUD and manual-trigger routes for recurring agent loops.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{AgentLoop, AgentMessage};
pub use rushdino_agent::{
    CreateAgentLoopInput as CreateAgentLoopBody, UpdateAgentLoopInput as UpdateAgentLoopBody,
};
use rushdino_common::Result;

use crate::{
    routes::common::{DeleteAck, LimitQuery},
    state::AppState,
    workspace_services,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAgentLoopsQuery {
    pub agent_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAgentLoopResponse {
    #[serde(rename = "loop")]
    pub loop_item: AgentLoop,
    pub message: AgentMessage,
}

pub async fn list_loops(
    State(state): State<AppState>,
    Query(query): Query<ListAgentLoopsQuery>,
) -> Result<Json<serde_json::Value>> {
    let items = workspace_services::list_loops(&state, query.agent_id.as_deref()).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub async fn get_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(workspace_services::get_loop(&state, &id).await?))
}

pub async fn create_loop(
    State(state): State<AppState>,
    Json(input): Json<CreateAgentLoopBody>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(workspace_services::create_loop(&state, input).await?))
}

pub async fn update_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(input): Json<UpdateAgentLoopBody>,
) -> Result<Json<AgentLoop>> {
    Ok(Json(
        workspace_services::update_loop(&state, &id, input).await?,
    ))
}

pub async fn delete_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    workspace_services::delete_loop(&state, &id).await?;
    Ok(Json(DeleteAck::new(id)))
}

pub async fn run_loop(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<RunAgentLoopResponse>> {
    let engine = state.engine()?;
    let (loop_item, message) = engine.run_agent_loop_now(&id).await?;
    Ok(Json(RunAgentLoopResponse { loop_item, message }))
}

pub async fn list_loop_runs(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<serde_json::Value>> {
    let items = workspace_services::list_loop_runs(&state, &id, query.limit.unwrap_or(20)).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn routine_bodies_keep_schema_names_and_patch_semantics() {
        assert_eq!(
            schemars::schema_for!(CreateAgentLoopBody).get("title"),
            Some(&json!("CreateAgentLoopBody"))
        );
        assert_eq!(
            schemars::schema_for!(UpdateAgentLoopBody).get("title"),
            Some(&json!("UpdateAgentLoopBody"))
        );
        let patch: UpdateAgentLoopBody =
            serde_json::from_value(json!({"runAt": null, "intervalSecs": 900})).unwrap();
        assert_eq!(patch.run_at, Some(None));
        assert_eq!(patch.interval_secs, Some(Some(900)));
        assert_eq!(patch.cron_expr, None);
    }
}
