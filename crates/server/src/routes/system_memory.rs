use axum::{extract::State, Json};

use rushdino_common::Result;

use crate::{
    memory_notes_service::{
        self, MemoryNotesResponse, RegisteredToolsResponse, SystemPromptResponse,
    },
    state::AppState,
};

pub async fn get_memory_notes(State(state): State<AppState>) -> Result<Json<MemoryNotesResponse>> {
    Ok(Json(memory_notes_service::get_memory_notes(&state).await?))
}

pub async fn get_system_prompt(State(state): State<AppState>) -> Result<Json<SystemPromptResponse>> {
    Ok(Json(memory_notes_service::get_system_prompt(&state).await?))
}

pub async fn get_registered_tools(
    State(state): State<AppState>,
) -> Result<Json<RegisteredToolsResponse>> {
    Ok(Json(
        memory_notes_service::get_registered_tools(&state).await?,
    ))
}
