//! Durable user requests routed through bounded, immutable Workflow phases.
use super::{
    process::ProcessDefinition, AuthenticatedOperator, OrchestrationService, PilotApiError,
};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_agent::WorkflowToolContext;
use rushdino_common::{
    models::DESKTOP_CONVERSATION_ID, orchestration::command_digest, AppError, Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

pub(super) const MAX_TASK_PHASES: usize = 8;
const MAX_TASK_CRITERIA: usize = 32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskInput {
    command_id: String,
    expected_version: u64,
    title: String,
    request: String,
    criteria: Vec<String>,
    project_id: String,
    preferred_process_id: Option<String>,
    #[serde(default = "auto_selection")]
    workflow_selection: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskCommand {
    command_id: String,
    expected_version: u64,
    action: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskListQuery {
    project_id: Option<String>,
}

impl TaskInput {
    fn validate(&mut self) -> Result<()> {
        validate_command_id(&self.command_id)?;
        if !matches!(
            self.workflow_selection.as_str(),
            "auto" | "pinned" | "adaptive"
        ) || (self.workflow_selection == "pinned" && self.preferred_process_id.is_none())
        {
            return Err(AppError::Validation(
                "workflowSelection must be auto, pinned (with a Workflow), or adaptive.".into(),
            ));
        }
        for (name, value, limit) in [
            ("title", self.title.as_str(), 128),
            ("request", self.request.as_str(), 8192),
            ("projectId", self.project_id.as_str(), 128),
        ] {
            if value.trim().is_empty() || value.len() > limit {
                return Err(AppError::Validation(format!(
                    "{name} must contain 1 to {limit} bytes."
                )));
            }
        }
        self.title = self.title.trim().to_owned();
        self.request = self.request.trim().to_owned();
        self.project_id = self.project_id.trim().to_owned();
        if self.criteria.is_empty()
            || self.criteria.len() > MAX_TASK_CRITERIA
            || self
                .criteria
                .iter()
                .any(|item| item.trim().is_empty() || item.len() > 4096)
        {
            return Err(AppError::Validation(
                "criteria require 1 to 32 nonempty items, each at most 4096 bytes.".into(),
            ));
        }
        self.criteria = self
            .criteria
            .iter()
            .map(|item| item.trim().to_owned())
            .collect();
        if let Some(id) = &mut self.preferred_process_id {
            *id = id.trim().to_owned();
            if id.is_empty() || id.len() > 128 {
                return Err(AppError::Validation(
                    "preferredProcessId must contain 1 to 128 bytes.".into(),
                ));
            }
        }
        Ok(())
    }
}

fn auto_selection() -> String {
    "auto".into()
}

fn validate_command_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > 128 {
        return Err(AppError::Validation(
            "commandId must contain 1 to 128 bytes.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<TaskListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(
        json!({"items": state.orchestration.task_list(&owner, query.project_id.as_deref()).await?}),
    ))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(mut input): Json<TaskInput>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    input.validate().map_err(api_error)?;
    let task = state
        .orchestration
        .task_create(&owner, input)
        .await
        .map_err(api_error)?;
    Ok(Json(task))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(
        state
            .orchestration
            .task_get(&owner, &id)
            .await
            .map_err(api_error)?,
    ))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(mut input): Json<TaskInput>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    input.validate().map_err(api_error)?;
    Ok(Json(
        state
            .orchestration
            .task_update(&owner, &id, input)
            .await
            .map_err(api_error)?,
    ))
}

pub(crate) async fn command(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<TaskCommand>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    validate_command_id(&request.command_id).map_err(api_error)?;
    Ok(Json(
        state
            .orchestration
            .task_command(&owner, &id, &request)
            .await
            .map_err(api_error)?,
    ))
}

fn api_error(error: AppError) -> PilotApiError {
    match error {
        AppError::Conflict(code) => PilotApiError::new(
            StatusCode::CONFLICT,
            &code,
            "Task changed or cannot perform that action in its current state.",
        ),
        AppError::NotFound(_) => PilotApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            "Task or Project was not found.",
        ),
        AppError::Validation(message) => {
            PilotApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_task", &message)
        }
        other => PilotApiError::Application(other),
    }
}

impl OrchestrationService {
    pub(super) async fn task_list(&self, owner: &str, project: Option<&str>) -> Result<Vec<Value>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT task_id FROM tasks WHERE owner_id=? AND (? IS NULL OR project_id=?) ORDER BY updated_at DESC,task_id LIMIT 200",
        )
        .bind(owner).bind(project).bind(project).fetch_all(self.store.pool()).await?;
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            let mut detail = self.task_get(owner, &id).await?;
            if let Some(object) = detail.as_object_mut() {
                object.remove("phases");
            }
            items.push(detail);
        }
        Ok(items)
    }

    pub(super) async fn task_get(&self, owner: &str, id: &str) -> Result<Value> {
        let row = sqlx::query("SELECT * FROM tasks WHERE owner_id=? AND task_id=?")
            .bind(owner)
            .bind(id)
            .fetch_optional(self.store.pool())
            .await?
            .ok_or_else(|| AppError::NotFound("Task".into()))?;
        let phase_rows = sqlx::query(
            "SELECT * FROM task_phases WHERE owner_id=? AND task_id=? ORDER BY ordinal",
        )
        .bind(owner)
        .bind(id)
        .fetch_all(self.store.pool())
        .await?;
        let mut phases = Vec::with_capacity(phase_rows.len());
        let mut current_process_name = None;
        for phase in phase_rows {
            let phase_state: String = phase.get("state");
            let workflow_id: Option<String> = phase.get("workflow_id");
            if phase_state == "completed" && workflow_id.is_none() {
                // A successful routing-only completion after prior evidence is a
                // planner decision, not an executed Workflow phase for the UI.
                continue;
            }
            let snapshot = phase
                .get::<Option<String>, _>("process_snapshot_json")
                .map(|encoded| serde_json::from_str::<Value>(&encoded).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            current_process_name = snapshot["name"].as_str().map(str::to_owned);
            let batch_rows=sqlx::query("SELECT b.ordinal,b.workflow_id,w.state,w.reason FROM task_script_batches b LEFT JOIN works w ON w.work_id=b.workflow_id WHERE b.phase_id=? ORDER BY b.ordinal").bind(phase.get::<String,_>("phase_id")).fetch_all(self.store.pool()).await?;
            let batches:Vec<Value>=batch_rows.into_iter().map(|b|json!({"ordinal":b.get::<i64,_>("ordinal"),"workflowId":b.get::<String,_>("workflow_id"),"state":b.get::<Option<String>,_>("state").unwrap_or_else(||"planned".into()),"reason":b.get::<Option<String>,_>("reason")})).collect();
            phases.push(json!({
                "id": phase.get::<String,_>("phase_id"),
                "ordinal": phase.get::<i64,_>("ordinal"),
                "process": snapshot,
                "workflowId": workflow_id,
                "batches": batches,
                "state": phase_state,
                "summary": phase.get::<Option<String>,_>("summary"),
                "reason": phase.get::<Option<String>,_>("reason"),
                "createdAt": phase.get::<String,_>("created_at"),
                "updatedAt": phase.get::<String,_>("updated_at"),
            }));
        }
        let spent_micros: i64 = sqlx::query_scalar(TASK_SPENT_MICROS)
            .bind(id)
            .fetch_one(self.store.pool())
            .await?;
        let criteria: Value = serde_json::from_str(&row.get::<String, _>("criteria_json"))
            .map_err(|_| AppError::Agent("Stored Task criteria are invalid.".into()))?;
        Ok(json!({
            "id": row.get::<String,_>("task_id"),
            "version": row.get::<i64,_>("version"),
            "title": row.get::<String,_>("title"),
            "request": row.get::<String,_>("request"),
            "criteria": criteria,
            "projectId": row.get::<String,_>("project_id"),
            "preferredProcessId": row.get::<Option<String>,_>("preferred_process_id"),
            "workflowSelection":row.get::<String,_>("workflow_selection"),
            "spentUsd": spent_micros as f64 / 1_000_000.0,
            "state": row.get::<String,_>("state"),
            "reason": row.get::<Option<String>,_>("reason"),
            "result": row.get::<Option<String>,_>("result"),
            "currentProcessName": current_process_name,
            "phaseCount": phases.len(),
            "createdAt": row.get::<String,_>("created_at"),
            "updatedAt": row.get::<String,_>("updated_at"),
            "phases": phases,
        }))
    }

    async fn task_create(&self, owner: &str, input: TaskInput) -> Result<Value> {
        let digest = command_digest(
            "task_create",
            &(
                &input.title,
                &input.request,
                &input.criteria,
                &input.project_id,
                &input.preferred_process_id,
                &input.workflow_selection,
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task payload".into()))?;
        if input.expected_version != 0 {
            return Err(AppError::Conflict("version_conflict".into()));
        }
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(existing) = sqlx::query("SELECT task_id,create_payload_digest FROM tasks WHERE owner_id=? AND create_command_id=?")
            .bind(owner).bind(&input.command_id).fetch_optional(&mut *tx).await? {
            if existing.get::<String,_>("create_payload_digest") != digest {
                return Err(AppError::Conflict("command_content_conflict".into()));
            }
            let id: String = existing.get("task_id");
            tx.commit().await?;
            let mut task = self.task_get(owner, &id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        validate_project_and_process(
            &mut tx,
            owner,
            &input.project_id,
            input.preferred_process_id.as_deref(),
        )
        .await?;
        let id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,preferred_process_id,workflow_selection,state,created_at,updated_at) VALUES(?,?,?,?,0,?,?,?,?,?,?,'draft',?,?)")
            .bind(&id).bind(owner).bind(&input.command_id).bind(&digest).bind(&input.title)
            .bind(&input.request).bind(serde_json::to_string(&input.criteria).map_err(|_| AppError::Validation("invalid Task criteria".into()))?)
            .bind(&input.project_id).bind(&input.preferred_process_id).bind(&input.workflow_selection).bind(&now).bind(&now).execute(&mut *tx).await?;
        tx.commit().await?;
        self.task_get(owner, &id).await
    }

    async fn task_update(&self, owner: &str, id: &str, input: TaskInput) -> Result<Value> {
        let digest = command_digest(
            "task_update",
            &(
                id,
                input.expected_version,
                &input.title,
                &input.request,
                &input.criteria,
                &input.project_id,
                &input.preferred_process_id,
                &input.workflow_selection,
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task payload".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if receipt(&mut tx, owner, id, &input.command_id, "update", &digest)
            .await?
            .is_some()
        {
            tx.commit().await?;
            let mut task = self.task_get(owner, id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        validate_project_and_process(
            &mut tx,
            owner,
            &input.project_id,
            input.preferred_process_id.as_deref(),
        )
        .await?;
        let row = task_row(&mut tx, owner, id).await?;
        check_version_state(&row, input.expected_version, &["draft"])?;
        let version = input.expected_version as i64 + 1;
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("UPDATE tasks SET version=?,title=?,request=?,criteria_json=?,project_id=?,preferred_process_id=?,workflow_selection=?,updated_at=? WHERE owner_id=? AND task_id=? AND version=? AND state='draft'")
            .bind(version).bind(&input.title).bind(&input.request)
            .bind(serde_json::to_string(&input.criteria).map_err(|_| AppError::Validation("invalid Task criteria".into()))?)
            .bind(&input.project_id).bind(&input.preferred_process_id).bind(&input.workflow_selection).bind(&now).bind(owner).bind(id).bind(input.expected_version as i64)
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO task_command_receipts(owner_id,task_id,command_id,operation,payload_digest,response_json,created_at) VALUES(?,?,?,'update',?,'{}',?)")
            .bind(owner).bind(id).bind(&input.command_id).bind(&digest).bind(&now).execute(&mut *tx).await?;
        tx.commit().await?;
        self.task_get(owner, id).await
    }

    async fn task_command(&self, owner: &str, id: &str, request: &TaskCommand) -> Result<Value> {
        let action = request.action.as_str();
        if !matches!(action, "start" | "cancel" | "resume") {
            return Err(AppError::Validation(
                "action must be start, cancel or resume".into(),
            ));
        }
        let digest = command_digest("task_command", &(id, request.expected_version, action))
            .map_err(|_| AppError::Validation("invalid Task command".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if receipt(&mut tx, owner, id, &request.command_id, action, &digest)
            .await?
            .is_some()
        {
            tx.commit().await?;
            let mut task = self.task_get(owner, id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        let row = task_row(&mut tx, owner, id).await?;
        let state: String = row.get("state");
        check_version(&row, request.expected_version)?;
        let now = chrono::Utc::now().to_rfc3339();
        match action {
            "start" => {
                if state != "draft" {
                    return Err(AppError::Conflict("task_not_draft".into()));
                }
                let preferred: Option<String> = row.get("preferred_process_id");
                let catalog = process_catalog_snapshot(&mut tx, owner).await?;
                if row.get::<String, _>("workflow_selection") != "adaptive"
                    && catalog.iter().all(|process| !process.available())
                {
                    return Err(AppError::Conflict("no_enabled_processes".into()));
                }
                let process = if let Some(id) = preferred.as_deref() {
                    let definition = catalog
                        .iter()
                        .find(|process| process.id == id)
                        .cloned()
                        .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
                    if !definition.available() {
                        return Err(AppError::Conflict("preferred_process_disabled".into()));
                    }
                    if row.get::<String, _>("workflow_selection") == "adaptive"
                        && definition.mode == Some(super::process::WorkflowMode::Fixed)
                    {
                        return Err(AppError::Conflict(
                            "adaptive_selection_rejects_fixed".into(),
                        ));
                    }
                    Some(definition)
                } else {
                    None
                };
                sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                    .bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                insert_phase(&mut tx, owner, id, 0, process.as_ref(), &catalog, &now).await?;
            }
            "cancel" => {
                if matches!(state.as_str(), "completed" | "cancelled") {
                    return Err(AppError::Conflict("task_terminal".into()));
                }
                let workflow: Option<String> = sqlx::query_scalar("SELECT workflow_id FROM task_phases WHERE task_id=? ORDER BY ordinal DESC LIMIT 1")
                    .bind(id).fetch_optional(&mut *tx).await?.flatten();
                let next_state = if workflow.is_some() {
                    "cancelling"
                } else {
                    "cancelled"
                };
                let reason = if workflow.is_some() {
                    "Child Workflow cancellation is in progress."
                } else {
                    "Cancelled before a child Workflow started."
                };
                sqlx::query("UPDATE tasks SET state=?,reason=?,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                    .bind(next_state).bind(reason).bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                if workflow.is_none() {
                    sqlx::query("UPDATE task_phases SET state='cancelled',reason=?,updated_at=? WHERE owner_id=? AND task_id=? AND state IN ('planning','planned')")
                        .bind(reason).bind(&now).bind(owner).bind(id).execute(&mut *tx).await?;
                }
            }
            "resume" => {
                if state != "needs_attention" {
                    return Err(AppError::Conflict("task_not_recoverable".into()));
                }
                let latest = sqlx::query(
                    "SELECT phase_id,ordinal,process_snapshot_json,catalog_snapshot_json,graph_json,workflow_id,state \
                     FROM task_phases WHERE owner_id=? AND task_id=? ORDER BY ordinal DESC LIMIT 1",
                )
                .bind(owner)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| AppError::Conflict("task_phase_missing".into()))?;
                let latest_id: String = latest.get("phase_id");
                recover_settled_prior_children(&mut tx, owner, id, &latest_id).await?;

                let graph_json: Option<String> = latest.get("graph_json");
                let workflow_id: Option<String> = sqlx::query_scalar("SELECT workflow_id FROM task_script_batches WHERE phase_id=? ORDER BY ordinal DESC LIMIT 1").bind(&latest_id).fetch_optional(&mut *tx).await?.or_else(||latest.get("workflow_id"));
                let latest_state: String = latest.get("state");
                if graph_json.is_some() || workflow_id.is_some() {
                    if graph_json.is_none() {
                        return Err(AppError::Conflict("child_recovery_required".into()));
                    }
                    let mut phase_state = "planned";
                    let mut task_state = "running";
                    if let Some(workflow) = workflow_id.as_deref() {
                        let child = sqlx::query(
                            "SELECT state,reason FROM works WHERE owner_id=? AND work_id=?",
                        )
                        .bind(owner)
                        .bind(workflow)
                        .fetch_optional(&mut *tx)
                        .await?;
                        match child {
                            None => {}
                            Some(child) => {
                                let child_state: String = child.get("state");
                                let child_reason: String = child.get("reason");
                                if child_reason == "deleted" {
                                    return Err(AppError::Conflict(
                                        "child_recovery_required".into(),
                                    ));
                                } else if matches!(child_state.as_str(), "completed" | "failed") {
                                    ensure_settled_task_children(&mut tx, owner, id).await?;
                                    phase_state = if child_state == "completed" {
                                        "completed"
                                    } else {
                                        "needs_attention"
                                    };
                                } else if child_state == "queued" && child_reason == "draft" {
                                    phase_state = "planned";
                                } else {
                                    return Err(AppError::Conflict(
                                        "child_recovery_required".into(),
                                    ));
                                }
                            }
                        }
                    }
                    sqlx::query("UPDATE task_phases SET state=?,reason=NULL,updated_at=? WHERE owner_id=? AND phase_id=?")
                        .bind(phase_state).bind(&now).bind(owner).bind(&latest_id).execute(&mut *tx).await?;

                    // An unknown outcome-planner response is never replayed. Retain its
                    // completed child evidence and open a fresh planning identity instead.
                    let outcome_attention: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM task_planner_calls WHERE owner_id=? AND phase_id=? AND stage='outcome' AND state='needs_attention')",
                    )
                    .bind(owner)
                    .bind(&latest_id)
                    .fetch_one(&mut *tx)
                    .await?;
                    if matches!(phase_state, "completed" | "needs_attention") && outcome_attention {
                        let ordinal = latest.get::<i64, _>("ordinal") + 1;
                        if ordinal as usize >= MAX_TASK_PHASES {
                            return Err(AppError::Conflict("task_phase_limit_reached".into()));
                        }
                        // The rejected outcome request owns the catalog it actually
                        // considered. Reusing the older execution-phase snapshot here
                        // would silently roll back process versions after recovery.
                        let request_json: String = sqlx::query_scalar(
                            "SELECT request_json FROM task_planner_calls WHERE owner_id=? AND phase_id=? AND stage='outcome' AND state='needs_attention'",
                        )
                        .bind(owner)
                        .bind(&latest_id)
                        .fetch_one(&mut *tx)
                        .await?;
                        let request: Value = serde_json::from_str(&request_json).map_err(|_| {
                            AppError::Validation("invalid persisted Task planning request".into())
                        })?;
                        let catalog_snapshot = request
                            .get("processes")
                            .filter(|catalog| catalog.is_array())
                            .map(|catalog| catalog.to_string())
                            .ok_or_else(|| {
                                AppError::Conflict("process_catalog_snapshot_missing".into())
                            })?;
                        insert_phase_snapshots(
                            &mut tx,
                            owner,
                            id,
                            ordinal,
                            None,
                            Some(&catalog_snapshot),
                            &now,
                        )
                        .await?;
                        task_state = "planning";
                    }
                    sqlx::query("UPDATE tasks SET state=?,reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                        .bind(task_state).bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                } else {
                    if !matches!(latest_state.as_str(), "planning" | "needs_attention") {
                        return Err(AppError::Conflict("child_recovery_required".into()));
                    }
                    let script_policy = latest
                        .get::<Option<String>, _>("process_snapshot_json")
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .is_some_and(|p| p["mode"].is_string());
                    if script_policy || row.get::<String, _>("workflow_selection") == "adaptive" {
                        sqlx::query("UPDATE task_phases SET state='planning',reason=NULL,updated_at=? WHERE phase_id=?").bind(&now).bind(&latest_id).execute(&mut *tx).await?;
                    } else {
                        let ordinal = latest.get::<i64, _>("ordinal") + 1;
                        if ordinal as usize >= MAX_TASK_PHASES {
                            return Err(AppError::Conflict("task_phase_limit_reached".into()));
                        }
                        let process_json: Option<String> = latest.get("process_snapshot_json");
                        let catalog_json: Option<String> = latest.get("catalog_snapshot_json");
                        insert_phase_snapshots(
                            &mut tx,
                            owner,
                            id,
                            ordinal,
                            process_json.as_deref(),
                            catalog_json.as_deref(),
                            &now,
                        )
                        .await?;
                    }
                    sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                        .bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                }
            }
            _ => unreachable!(),
        }
        sqlx::query("INSERT INTO task_command_receipts(owner_id,task_id,command_id,operation,payload_digest,response_json,created_at) VALUES(?,?,?,?,?,'{}',?)")
            .bind(owner).bind(id).bind(&request.command_id).bind(action).bind(&digest).bind(&now).execute(&mut *tx).await?;
        tx.commit().await?;
        self.task_get(owner, id).await
    }

    pub(crate) async fn task_tool(
        &self,
        context: WorkflowToolContext,
        args: Value,
    ) -> Result<Value> {
        let owner = self.graph_owner()?;
        let project_run = self.project_run_authority(&context).await?;
        let run = sqlx::query("SELECT source,state,conversation_id FROM runtime_runs WHERE id=?")
            .bind(&context.run_id)
            .fetch_optional(self.store.pool())
            .await?
            .ok_or_else(|| {
                AppError::Validation(
                    "task requires a persisted foreground or Project Main run".into(),
                )
            })?;
        let source: Option<String> = run.get("source");
        let state: String = run.get("state");
        let conversation: Option<String> = run.get("conversation_id");
        let foreground = source.is_none()
            && state == "running"
            && conversation.as_deref() == Some(DESKTOP_CONVERSATION_ID)
            && context.conversation_id == DESKTOP_CONVERSATION_ID;
        if !foreground && project_run.is_none() {
            return Err(AppError::Validation(
                "task requires a trusted foreground Main or active Project Main run".into(),
            ));
        }
        let project = project_run.as_ref().map(|run| run.project_id.as_str());
        let requested_project = args.get("projectId").and_then(Value::as_str);
        if let (Some(bound), Some(requested)) = (project, requested_project) {
            if bound != requested {
                return Err(AppError::Validation(
                    "projectId does not match the trusted Project context".into(),
                ));
            }
        }
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".into()))?
            .to_owned();
        if action == "process_list" {
            return Ok(json!({"items": self.process_list(owner).await?}));
        }
        if matches!(action.as_str(), "process_create" | "process_update") {
            let input: super::process::ProcessInput =
                serde_json::from_value(args["definition"].clone()).map_err(|_| {
                    AppError::Validation(
                        "definition must be a Workflow definition with expectedVersion.".into(),
                    )
                })?;
            let id = if action == "process_update" {
                Some(
                    args["processId"]
                        .as_str()
                        .ok_or_else(|| AppError::Validation("processId is required.".into()))?,
                )
            } else {
                None
            };
            return serde_json::to_value(self.process_save(owner, id, input).await?)
                .map_err(|_| AppError::Agent("Workflow cannot be encoded.".into()));
        }
        if action == "list" {
            return Ok(
                json!({"items": self.task_list(owner, project.or(requested_project)).await?}),
            );
        }
        let command_id = tool_command_id(&context)?;
        match action.as_str() {
            "create" => {
                let project_id = project.or(requested_project).ok_or_else(|| {
                    AppError::Validation("projectId is required to create a Task".into())
                })?;
                if let (Some(bound), Some(requested)) = (project, Some(project_id)) {
                    if bound != requested {
                        return Err(AppError::Validation(
                            "projectId does not match the trusted Project context".into(),
                        ));
                    }
                }
                let mut input = tool_task_input(&args, &command_id, 0, project_id)?;
                input.validate()?;
                self.task_create(owner, input).await
            }
            "get" | "update" | "start" | "cancel" | "resume" => {
                let id = args
                    .get("taskId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("taskId is required".into()))?;
                self.ensure_task_project(
                    owner,
                    id,
                    project.or(requested_project.filter(|_| action != "update")),
                )
                .await?;
                match action.as_str() {
                    "get" => self.task_get(owner, id).await,
                    "update" => {
                        let expected = args
                            .get("expectedVersion")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                AppError::Validation("expectedVersion is required".into())
                            })?;
                        let bound = match project.or(requested_project) {
                            Some(project) => project.to_owned(),
                            None => sqlx::query_scalar::<_, String>(
                                "SELECT project_id FROM tasks WHERE owner_id=? AND task_id=?",
                            )
                            .bind(owner)
                            .bind(id)
                            .fetch_optional(self.store.pool())
                            .await?
                            .ok_or_else(|| AppError::NotFound("Task".into()))?,
                        };
                        let mut input = tool_task_input(&args, &command_id, expected, &bound)?;
                        input.validate()?;
                        self.task_update(owner, id, input).await
                    }
                    _ => {
                        let expected_version = args
                            .get("expectedVersion")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                AppError::Validation("expectedVersion is required".into())
                            })?;
                        self.task_command(
                            owner,
                            id,
                            &TaskCommand {
                                command_id,
                                expected_version,
                                action,
                            },
                        )
                        .await
                    }
                }
            }
            _ => Err(AppError::Validation("unsupported Task action".into())),
        }
    }

    async fn ensure_task_project(
        &self,
        owner: &str,
        id: &str,
        project: Option<&str>,
    ) -> Result<()> {
        let found: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM tasks WHERE owner_id=? AND task_id=?")
                .bind(owner)
                .bind(id)
                .fetch_optional(self.store.pool())
                .await?;
        match (found.as_deref(), project) {
            (None, _) => Err(AppError::NotFound("Task".into())),
            (Some(found), Some(expected)) if found != expected => Err(AppError::Validation(
                "Task belongs to a different Project".into(),
            )),
            _ => Ok(()),
        }
    }
}

fn tool_task_input(
    args: &Value,
    command_id: &str,
    expected_version: u64,
    project_id: &str,
) -> Result<TaskInput> {
    serde_json::from_value(json!({
        "commandId": command_id,
        "expectedVersion": expected_version,
        "title": args.get("title").cloned().unwrap_or(Value::Null),
        "request": args.get("request").cloned().unwrap_or(Value::Null),
        "criteria": args.get("criteria").cloned().unwrap_or(Value::Null),
        "projectId": project_id,
        "preferredProcessId": args.get("preferredProcessId").cloned().unwrap_or(Value::Null),
        "workflowSelection": args.get("workflowSelection").cloned().unwrap_or(json!("auto")),
    }))
    .map_err(|_| AppError::Validation("invalid Task arguments".into()))
}

fn tool_command_id(context: &WorkflowToolContext) -> Result<String> {
    let digest = command_digest(
        "task_tool",
        &(context.run_id.as_str(), context.tool_call_id.as_str()),
    )
    .map_err(|_| AppError::Validation("invalid Task tool identity".into()))?;
    Ok(format!("tool-{}", &digest[..48]))
}

async fn validate_project_and_process(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    project: &str,
    preferred: Option<&str>,
) -> Result<()> {
    let path: Option<String> = sqlx::query_scalar("SELECT path FROM projects WHERE id=?")
        .bind(project)
        .fetch_optional(&mut **tx)
        .await?;
    let path = path.ok_or_else(|| AppError::NotFound("Project".into()))?;
    let canonical = tokio::fs::canonicalize(&path).await.map_err(|_| {
        AppError::Validation(
            "Set an existing Project workspace path before creating a Task.".into(),
        )
    })?;
    if !tokio::fs::metadata(&canonical).await?.is_dir() {
        return Err(AppError::Validation(
            "Project workspace path must be a directory.".into(),
        ));
    }
    if let Some(id) = preferred {
        let process = process_snapshot(tx, owner, id).await?;
        if !process.enabled {
            return Err(AppError::Conflict("preferred_process_disabled".into()));
        }
    }
    Ok(())
}

pub(super) async fn process_catalog_snapshot(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
) -> Result<Vec<ProcessDefinition>> {
    super::process::process_catalog_in(tx, owner).await
}

async fn process_snapshot(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    id: &str,
) -> Result<ProcessDefinition> {
    super::process::process_catalog_in(tx, owner)
        .await?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::NotFound("Workflow process".into()))
}

async fn task_row<'a>(
    tx: &mut Transaction<'a, Sqlite>,
    owner: &str,
    id: &str,
) -> Result<sqlx::sqlite::SqliteRow> {
    sqlx::query("SELECT * FROM tasks WHERE owner_id=? AND task_id=?")
        .bind(owner)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Task".into()))
}

fn check_version(row: &sqlx::sqlite::SqliteRow, expected: u64) -> Result<()> {
    if row.get::<i64, _>("version") as u64 != expected {
        return Err(AppError::Conflict("version_conflict".into()));
    }
    Ok(())
}

fn check_version_state(
    row: &sqlx::sqlite::SqliteRow,
    expected: u64,
    states: &[&str],
) -> Result<()> {
    check_version(row, expected)?;
    let state: String = row.get("state");
    if !states.contains(&state.as_str()) {
        return Err(AppError::Conflict("task_not_draft".into()));
    }
    Ok(())
}

/// USD the Task's planner calls and the Workflows of its phases and batches
/// have used, or still hold while a call is in flight.
const TASK_SPENT_MICROS: &str = concat!(
    spent_micros_sum!(),
    "(origin='task' AND source_id=?1) OR (origin='workflow_node' AND source_id IN ( \
       SELECT workflow_id FROM task_phases WHERE task_id=?1 AND workflow_id IS NOT NULL \
       UNION SELECT workflow_id FROM task_script_batches WHERE task_id=?1))"
);

async fn receipt(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    command: &str,
    operation: &str,
    digest: &str,
) -> Result<Option<bool>> {
    let row = sqlx::query("SELECT operation,payload_digest FROM task_command_receipts WHERE owner_id=? AND task_id=? AND command_id=?")
        .bind(owner).bind(task).bind(command).fetch_optional(&mut **tx).await?;
    match row {
        None => Ok(None),
        Some(row)
            if row.get::<String, _>("operation") == operation
                && row.get::<String, _>("payload_digest") == digest =>
        {
            Ok(Some(true))
        }
        Some(_) => Err(AppError::Conflict("command_content_conflict".into())),
    }
}

async fn insert_phase(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    ordinal: i64,
    process: Option<&ProcessDefinition>,
    catalog: &[ProcessDefinition],
    now: &str,
) -> Result<()> {
    let snapshot = process
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| AppError::Validation("invalid process snapshot".into()))?;
    let catalog = serde_json::to_string(catalog)
        .map_err(|_| AppError::Validation("invalid process catalog snapshot".into()))?;
    insert_phase_snapshots(
        tx,
        owner,
        task,
        ordinal,
        snapshot.as_deref(),
        Some(&catalog),
        now,
    )
    .await
}

async fn insert_phase_snapshots(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    ordinal: i64,
    process_snapshot_json: Option<&str>,
    catalog_snapshot_json: Option<&str>,
    now: &str,
) -> Result<()> {
    if catalog_snapshot_json.is_none() {
        return Err(AppError::Conflict(
            "process_catalog_snapshot_missing".into(),
        ));
    }
    let phase_id = format!("phase_{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,process_snapshot_json,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
        .bind(phase_id).bind(owner).bind(task).bind(ordinal).bind(process_snapshot_json).bind(catalog_snapshot_json).bind("planning").bind(now).bind(now)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn ensure_settled_task_children(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
) -> Result<()> {
    let unsettled: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM (SELECT owner_id,task_id,workflow_id FROM task_phases UNION SELECT owner_id,task_id,workflow_id FROM task_script_batches) p LEFT JOIN works w ON w.owner_id=p.owner_id AND w.work_id=p.workflow_id \
         WHERE p.owner_id=? AND p.task_id=? AND p.workflow_id IS NOT NULL AND \
         (w.work_id IS NULL OR w.reason='deleted' OR w.state NOT IN ('completed','failed') OR \
         EXISTS(SELECT 1 FROM workflow_attempts a WHERE a.owner_id=p.owner_id AND a.work_id=p.workflow_id AND a.status IN ('running','unknown'))))",
    ).bind(owner).bind(task).fetch_one(&mut **tx).await?;
    if unsettled {
        return Err(AppError::Conflict("child_recovery_required".into()));
    }
    Ok(())
}

async fn recover_settled_prior_children(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    latest_phase_id: &str,
) -> Result<()> {
    let phases = sqlx::query(
        "SELECT phase_id,workflow_id FROM task_phases WHERE owner_id=? AND task_id=? AND phase_id<>? ORDER BY ordinal",
    )
    .bind(owner)
    .bind(task)
    .bind(latest_phase_id)
    .fetch_all(&mut **tx)
    .await?;
    for phase in phases {
        let phase_id: String = phase.get("phase_id");
        let workflow: Option<String> = phase.get("workflow_id");
        let Some(workflow) = workflow else { continue };
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM works WHERE owner_id=? AND work_id=? AND reason <> 'deleted' \
             AND NOT EXISTS(SELECT 1 FROM workflow_attempts WHERE owner_id=works.owner_id AND work_id=works.work_id AND status IN ('running','unknown'))",
        )
        .bind(owner)
        .bind(workflow)
        .fetch_optional(&mut **tx)
        .await?;
        if !matches!(state.as_deref(), Some("completed" | "failed")) {
            return Err(AppError::Conflict("child_recovery_required".into()));
        }
        if state.as_deref() == Some("completed") {
            sqlx::query("UPDATE task_phases SET state='completed',reason=NULL,updated_at=? WHERE owner_id=? AND phase_id=? AND state<>'completed'")
                .bind(chrono::Utc::now().to_rfc3339()).bind(owner).bind(phase_id).execute(&mut **tx).await?;
        }
    }
    Ok(())
}
