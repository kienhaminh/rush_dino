//! Resume validates the pinned policy and observed readiness, durably binds the chosen
//! connection and then schedules dispatch; the planner launches from durable state.
use super::{
    connection_context as context, connections::error, probe_api::owner, AuthenticatedOperator,
    PilotApiError,
};
use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_common::orchestration::{command_digest, command_operation, parse_resume};
use serde_json::Value;
pub async fn work_command(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(work): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), PilotApiError> {
    let service = &state.orchestration;
    let owner = owner(service, principal)?;
    if service.store.is_graph_work(&owner, &work).await? {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "workflow_command_required",
            "Use the workflow control endpoint for graph Work.",
        ));
    }
    if command_operation(&body).as_deref() == Some("reconcile") {
        let (status, v) = service.submit_reconcile(&owner, &work, &body).await?;
        return Ok((status, Json(v)));
    }
    if command_operation(&body).as_deref() == Some("cancel") {
        let (status, v) = service.submit_cancel(&owner, &work, &body).await?;
        return Ok((status, Json(v)));
    }
    let c = parse_resume(&body).map_err(|_| {
        PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_work_command",
            "Expected a valid resume, cancel or reconcile command.",
        )
    })?;
    let digest =
        command_digest(&format!("resume:{work}"), &c).map_err(|_| error("invalid_work_command"))?;
    if let Some(v) = service
        .store
        .lookup_replay(&owner, &work, &c.command_id, &digest)
        .await?
    {
        return Ok((StatusCode::OK, Json(v)));
    }
    service.require_work_authority()?;
    if c.schema_version != 1 {
        return Err(error("unsupported_schema_version"));
    }
    if c.payload.task != rushdino_common::orchestration::ProbeTask::Planner {
        return Err(error("resume_requires_planner"));
    }
    let guard = service.launch_gate.lock().await;
    if let Some(v) = service
        .store
        .lookup_replay(&owner, &work, &c.command_id, &digest)
        .await?
    {
        return Ok((StatusCode::OK, Json(v)));
    }
    if service.store.is_setup_work(&owner, &work).await? {
        return Err(error("setup_work_not_runnable"));
    }
    service.store.expire_waiting_work(&owner, &work).await?;
    let snapshot = service
        .store
        .get_work(&owner, &work)
        .await?
        .ok_or_else(|| {
            PilotApiError::new(StatusCode::NOT_FOUND, "work_not_found", "Work not found.")
        })?;
    // Only an expired (failed) Work maps to deadline expiry; an exhausted planning
    // budget stays waiting and is rejected below with its specific limit code.
    if snapshot["state"] == "failed" && snapshot["reason"] == "budget_exhausted" {
        return Err(error("deadline_expired"));
    }
    // Resume cannot clear a cancel fence; no new command ID bypasses it.
    if !snapshot["cancellation"].is_null() {
        return Err(error("work_cancelled"));
    }
    let report = service
        .connection_report(&owner, Some(&work), c.payload.task)
        .await?;
    let items = report["items"]
        .as_array()
        .ok_or_else(|| error("connection_not_ready"))?;
    let candidate = if let Some(id) = &c.payload.preferred_connection_id {
        items.iter().find(|i| i["connectionId"] == id.as_str())
    } else {
        items.iter().find(|i| i["readiness"] == "ready")
    }
    .ok_or_else(|| error("connection_not_ready"))?;
    if candidate["readiness"] != "ready" {
        return Err(error("connection_not_ready"));
    }
    let id = candidate["connectionId"]
        .as_str()
        .ok_or_else(|| error("connection_not_ready"))?;
    let current = context::inspect(service.connection(id)?).await?;
    if candidate["contextFingerprint"] != current.fingerprint {
        return Err(error("connection_context_changed"));
    }
    let evidence = candidate["qualifiedEvidenceIds"]
        .as_array()
        .ok_or_else(|| error("connection_not_ready"))?
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    if evidence.len() != 6 {
        return Err(error("connection_not_ready"));
    }
    let v = service
        .store
        .resume_work(
            &owner,
            &work,
            &c,
            &digest,
            super::work_store::ResumeBinding {
                connection: id,
                fingerprint: &current.fingerprint,
                evidence_ids: &evidence,
                requested_model: candidate["effectiveModel"].as_str(),
            },
        )
        .await?;
    drop(guard);
    service.fault("crash-after-resume-commit");
    if v["replayed"] != true {
        service.start_planning_dispatch();
    }
    Ok((
        if v["replayed"] == true {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(v),
    ))
}
