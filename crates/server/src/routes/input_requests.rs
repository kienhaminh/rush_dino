use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rushdino_agent::{
    danger,
    observations::{Evidence, NewObservation, ObservationKind, ObservationStore, Provenance},
    InputRequest, InputRequestResult, InputRequestStatus,
};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestDecision {
    pub status: InputRequestStatus,
    #[serde(default)]
    pub values: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestResponse {
    pub request_id: String,
    pub status: InputRequestStatus,
}

#[derive(Debug, Serialize)]
pub struct InputRequestList {
    pub items: Vec<rushdino_agent::InputRequest>,
}

/// `GET /api/input-requests`: the questions waiting for the user, across conversations.
pub async fn list_input_requests(State(state): State<AppState>) -> Json<InputRequestList> {
    Json(InputRequestList {
        items: state.input_gate.list_pending().await,
    })
}

pub async fn resolve_input_request(
    State(state): State<AppState>,
    Path(request_id): Path<String>,
    Json(body): Json<InputRequestDecision>,
) -> Result<Json<InputRequestResponse>> {
    let result = match body.status {
        InputRequestStatus::Submitted => {
            let values = body.values.ok_or_else(|| {
                AppError::Validation("submitted input request requires values".to_owned())
            })?;
            InputRequestResult::submitted(values)
        }
        InputRequestStatus::Cancelled => {
            if body.values.is_some() {
                return Err(AppError::Validation(
                    "cancelled input request must not include values".to_owned(),
                ));
            }
            InputRequestResult::cancelled()
        }
    };

    let request = state
        .input_gate
        .resolve(&request_id, result.clone())
        .await?;

    let _ = state
        .runtime_logs
        .insert(
            "info",
            "input_request",
            "input request resolved",
            Some(json!({
                "requestId": request_id.clone(),
                "runId": request.run_id,
                "conversationId": request.conversation_id,
                "status": result.status,
            })),
        )
        .await;

    if let Err(error) = record_rejection(&state, &request, &result).await {
        tracing::warn!(%error, "a rejected approval was not recorded");
    }

    Ok(Json(InputRequestResponse {
        request_id,
        status: result.status,
    }))
}

/// The user's answer to an approval question that is not `allow` appends a `rejection`
/// Observation (ADR 0035). Only the question's own title is stored as content, never the
/// agent's command, so agent text cannot pass as the user's words.
async fn record_rejection(
    state: &AppState,
    request: &InputRequest,
    result: &InputRequestResult,
) -> Result<()> {
    let spec = &request.payload.spec;
    let allowed = result.status == InputRequestStatus::Submitted
        && result
            .values
            .as_ref()
            .and_then(|values| values["decision"].as_str())
            == Some("allow");
    if !danger::is_approval(spec) || allowed {
        return Ok(());
    }
    let project_id: Option<String> =
        sqlx::query_scalar("SELECT project_id FROM conversations WHERE id=?")
            .bind(&request.conversation_id)
            .fetch_optional(state.pool().as_ref())
            .await?
            .flatten();
    ObservationStore::new(state.pool())
        .append(NewObservation {
            source_id: format!("approval:{}", request.request_id),
            project_id,
            provenance: Provenance::User,
            kind: ObservationKind::Rejection,
            signal: Some("approval_denied".to_owned()),
            content: format!("The user denied this request: {}.", spec.title),
            evidence: Evidence {
                conversation_id: Some(request.conversation_id.clone()),
                run_id: request.run_id.clone(),
                input_request_id: Some(request.request_id.clone()),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(())
}
