use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rushdino_agent::{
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

/// The user's answer to the shell Guard's approval question that is not `allow` appends a
/// `system` rejection in the scope the command ran in (ADR 0035). The content is fixed, so
/// neither the agent's command nor a question the agent wrote can pass as a signal.
async fn record_rejection(
    state: &AppState,
    request: &InputRequest,
    result: &InputRequestResult,
) -> Result<()> {
    let Some(approval) = &request.payload.approval else {
        return Ok(());
    };
    let allowed = result.status == InputRequestStatus::Submitted
        && result
            .values
            .as_ref()
            .and_then(|values| values["decision"].as_str())
            == Some("allow");
    if allowed {
        return Ok(());
    }
    let project_id = approval
        .scope
        .as_ref()
        .and_then(|scope| scope.project_id())
        .map(str::to_owned);
    ObservationStore::new(state.pool())
        .append(NewObservation {
            source_id: format!("approval:{}", request.request_id),
            project_id,
            provenance: Provenance::System,
            kind: ObservationKind::Rejection,
            signal: Some("approval_denied".to_owned()),
            content: "The user did not allow a risky command.".to_owned(),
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
