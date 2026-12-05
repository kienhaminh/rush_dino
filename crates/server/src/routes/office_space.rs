//! Routes for the Office Space (`builtin:office`): pages, and asking Main about one.
//! The page rules live in `crate::spaces::office`.

use axum::{
    extract::{Path as AxumPath, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::Result;

use crate::routes::common::DeleteAck;
use crate::run_operations::SteeringInput;
#[cfg(test)]
use crate::spaces::office::page_prompt;
use crate::spaces::office::{NewPage, Page, PagePatch, Writer};
use crate::state::AppState;

pub async fn list_pages(State(state): State<AppState>) -> Result<Json<Value>> {
    let items = state.office_store().list().await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_page(
    State(state): State<AppState>,
    Json(payload): Json<NewPage>,
) -> Result<Json<Page>> {
    Ok(Json(
        state.office_store().create(payload, Writer::Operator).await?,
    ))
}

pub async fn get_page(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Page>> {
    Ok(Json(state.office_store().get(&id).await?))
}

pub async fn update_page(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<PagePatch>,
) -> Result<Json<Page>> {
    Ok(Json(
        state
            .office_store()
            .update(&id, payload, Writer::Operator)
            .await?,
    ))
}

pub async fn delete_page(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<DeleteAck>> {
    state.office_store().delete_forever(&id).await?;
    Ok(Json(DeleteAck::new(id)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    pub message: String,
    pub steering: Option<SteeringInput>,
}

pub async fn ask_about_page(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<AskRequest>,
) -> Result<Json<Value>> {
    Ok(Json(
        state
            .office_store()
            .ask_about_page(
                &state.runtime,
                &state.operator.principal().id,
                &id,
                &payload.message,
                payload.steering,
            )
            .await?,
    ))
}

#[cfg(test)]
#[path = "office_space_tests.rs"]
mod tests;
