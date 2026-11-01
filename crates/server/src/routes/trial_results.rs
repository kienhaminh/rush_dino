use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    Json,
};

use rushdino_agent::experiments::results::ExperimentResults;
use rushdino_common::{AppError, Result};

use super::trials::project_path;
use crate::state::AppState;

pub async fn get_results(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<ExperimentResults>> {
    let engine = state.engine()?;
    let mut folders = BTreeMap::new();
    for input in engine.trials().inputs(&id).await? {
        let Some(project) = input.project_id else {
            continue;
        };
        if folders.contains_key(&project) {
            continue;
        }
        match project_path(&state, &project).await {
            Ok(path) => {
                folders.insert(project, path);
            }
            Err(AppError::NotFound(_) | AppError::Validation(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Json(engine.experiment_results(&id, &folders).await?))
}
