//! HTTP handlers for Settings › Evals & System Hill-Climbing Tuning.
//! All persistence, cost estimation, and hill-climb orchestration lives in `crate::eval_tuning_service`.

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_common::Result;
use rushdino_dreaming::eval_store::{
    EvalPromptVersionRecord, EvalRunDetail, EvalRunRecord, EvalSuiteRecord,
};
use serde_json::{json, Value};

use crate::{
    eval_tuning_service::{
        self, ApplyEvalRunRequest, EstimateEvalRunRequest, EvalEstimateResponse,
        EvalModelsResponse, EvalRollbackBundleResponse, EvalRunsResponse, EvalSuitesResponse,
        EvalTemplatesResponse, EvalVersionsResponse, ImportSuiteRequest, StartEvalRunRequest,
    },
    routes::common::LimitQuery,
    state::AppState,
};

pub async fn list_suites(State(state): State<AppState>) -> Result<Json<EvalSuitesResponse>> {
    Ok(Json(eval_tuning_service::list_suites(&state).await?))
}

pub async fn import_suite(
    State(state): State<AppState>,
    Json(payload): Json<ImportSuiteRequest>,
) -> Result<Json<EvalSuiteRecord>> {
    Ok(Json(
        eval_tuning_service::import_suite(&state, payload).await?,
    ))
}

pub async fn delete_suite(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    eval_tuning_service::delete_suite(&state, &id).await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn list_templates() -> Json<EvalTemplatesResponse> {
    Json(eval_tuning_service::list_templates())
}

pub async fn list_models(State(state): State<AppState>) -> Result<Json<EvalModelsResponse>> {
    Ok(Json(eval_tuning_service::list_eval_models(&state).await?))
}

pub async fn estimate_run(
    State(state): State<AppState>,
    Json(payload): Json<EstimateEvalRunRequest>,
) -> Result<Json<EvalEstimateResponse>> {
    Ok(Json(
        eval_tuning_service::estimate_run_cost(&state, payload).await?,
    ))
}

pub async fn list_runs(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<EvalRunsResponse>> {
    let limit = query.limit.unwrap_or(40).clamp(1, 200);
    Ok(Json(eval_tuning_service::list_runs(&state, limit).await?))
}

pub async fn start_run(
    State(state): State<AppState>,
    Json(payload): Json<StartEvalRunRequest>,
) -> Result<Json<EvalRunRecord>> {
    Ok(Json(eval_tuning_service::start_run(&state, payload).await?))
}

pub async fn get_run_detail(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<EvalRunDetail>> {
    Ok(Json(
        eval_tuning_service::get_run_detail(&state, &id).await?,
    ))
}

pub async fn stop_run(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<EvalRunRecord>> {
    Ok(Json(eval_tuning_service::stop_run(&state, &id).await?))
}

pub async fn apply_run(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<ApplyEvalRunRequest>,
) -> Result<Json<EvalPromptVersionRecord>> {
    Ok(Json(
        eval_tuning_service::apply_run(&state, &id, payload).await?,
    ))
}

pub async fn list_versions(
    State(state): State<AppState>,
    Query(query): Query<LimitQuery>,
) -> Result<Json<EvalVersionsResponse>> {
    let limit = query.limit.unwrap_or(40).clamp(1, 200);
    Ok(Json(
        eval_tuning_service::list_versions(&state, limit).await?,
    ))
}

pub async fn rollback_version(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<EvalPromptVersionRecord>> {
    Ok(Json(
        eval_tuning_service::rollback_version(&state, &id).await?,
    ))
}

pub async fn rollback_bundle(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<EvalRollbackBundleResponse>> {
    Ok(Json(
        eval_tuning_service::rollback_bundle(&state, &id).await?,
    ))
}
