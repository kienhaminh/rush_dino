//! Epoch history and diffs with their token cost.
use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_agent::{
    epoch::{
        diff::{self, EpochDiff},
        Epoch, EpochStore,
    },
    tracing::{
        cohort::{self, CohortDelta, CohortFigures},
        rollup::{self, RollupFilter},
    },
};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochListQuery {
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochListItem {
    pub epoch_id: String,
    pub digest: String,
    pub bound_at: String,
    /// Estimated tokens of the system prompt layers.
    pub static_tokens: i64,
    pub skills: usize,
    pub agents: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochListResponse {
    pub items: Vec<EpochListItem>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerCall {
    pub a: Option<f64>,
    pub b: Option<f64>,
    pub delta: Option<f64>,
}

/// Served calls of each Epoch; present only when both Epochs served calls.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    pub prompt_tokens_per_call: PerCall,
    pub a: CohortFigures,
    pub b: CohortFigures,
    pub delta: CohortDelta,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochDiffResponse {
    #[serde(flatten)]
    pub diff: EpochDiff,
    pub measured: Option<Measured>,
}

fn store(state: &AppState) -> EpochStore {
    EpochStore::new(state.pool())
}

pub async fn list_epochs(
    State(state): State<AppState>,
    Query(query): Query<EpochListQuery>,
) -> Result<Json<EpochListResponse>> {
    let store = store(&state);
    let history = match (query.conversation_id, query.workflow_id) {
        (Some(conversation), None) => store.conversation_history(&conversation).await?,
        (None, Some(workflow)) => store.workflow_run_history(&workflow).await?,
        _ => {
            return Err(AppError::Validation(
                "pass exactly one of conversationId or workflowId".into(),
            ));
        }
    };
    let items = history
        .into_iter()
        .map(|(epoch, bound_at)| EpochListItem {
            static_tokens: diff::diff(&epoch, &epoch).static_tokens.a,
            skills: epoch.snapshot.layers.skill_index().len(),
            agents: epoch.snapshot.agents.len(),
            epoch_id: epoch.id,
            digest: epoch.digest,
            bound_at,
        })
        .collect();
    Ok(Json(EpochListResponse { items }))
}

async fn load(store: &EpochStore, id: &str) -> Result<Epoch> {
    store
        .get(id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("epoch {id} not found")))
}

async fn served(state: &AppState, epoch_id: &str) -> Result<CohortFigures> {
    let filter = RollupFilter {
        epoch_id: Some(epoch_id.to_owned()),
        ..Default::default()
    };
    Ok(cohort::figures(
        &rollup::rows(state.pool().as_ref(), &filter).await?,
    ))
}

pub async fn diff_epochs(
    State(state): State<AppState>,
    Path((a, b)): Path<(String, String)>,
) -> Result<Json<EpochDiffResponse>> {
    let store = store(&state);
    let (epoch_a, epoch_b) = (load(&store, &a).await?, load(&store, &b).await?);
    let (served_a, served_b) = (served(&state, &a).await?, served(&state, &b).await?);
    let measured = (served_a.calls > 0 && served_b.calls > 0).then(|| {
        let per_call = |figures: &CohortFigures| {
            (figures.calls > 0).then(|| figures.tokens.prompt as f64 / figures.calls as f64)
        };
        let (call_a, call_b) = (per_call(&served_a), per_call(&served_b));
        Measured {
            prompt_tokens_per_call: PerCall {
                a: call_a,
                b: call_b,
                delta: call_a.zip(call_b).map(|(a, b)| b - a),
            },
            delta: cohort::delta(&served_a, &served_b),
            a: served_a,
            b: served_b,
        }
    });
    Ok(Json(EpochDiffResponse {
        diff: diff::diff(&epoch_a, &epoch_b),
        measured,
    }))
}
