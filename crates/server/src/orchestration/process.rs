//! Versioned reusable guidance for one Task phase; node plans belong to executions.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_common::{
    orchestration::{validate_workflow_graph, WorkflowGraph, WorkflowValidator},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection};

use super::{AuthenticatedOperator, OrchestrationService, PilotApiError};
use crate::state::AppState;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProcessDefinition {
    pub id: String,
    pub version: u64,
    pub name: String,
    pub purpose: String,
    pub instructions: String,
    pub completion_criteria: Vec<String>,
    pub enabled: bool,
    pub max_nodes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<WorkflowMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<WorkflowGraph>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<WorkflowValidator>,
    #[serde(default = "approved")]
    pub review_state: String,
    pub created_at: String,
    pub updated_at: String,
}

fn approved() -> String {
    "approved".into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkflowMode {
    Fixed,
    Adaptive,
}

impl ProcessDefinition {
    pub(super) fn available(&self) -> bool {
        self.enabled && (self.mode.is_none() || self.review_state == "approved")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProcessInput {
    expected_version: u64,
    name: String,
    purpose: String,
    instructions: String,
    completion_criteria: Vec<String>,
    enabled: bool,
    max_nodes: usize,
    #[serde(default)]
    mode: Option<WorkflowMode>,
    #[serde(default)]
    graph: Option<WorkflowGraph>,
    #[serde(default)]
    validator: Option<WorkflowValidator>,
}

impl ProcessInput {
    fn validate(&self) -> Result<()> {
        if let Some(mode) = self.mode {
            let validator = self
                .validator
                .as_ref()
                .or_else(|| self.graph.as_ref()?.validator.as_ref())
                .ok_or_else(|| {
                    AppError::Validation("Every scripted Workflow requires a validator.".into())
                })?;
            if validator.source.trim().is_empty()
                || validator.source.len() > 65536
                || validator.criteria != self.completion_criteria
            {
                return Err(AppError::Validation(
                    "Workflow validator must cover exactly the Workflow completion criteria."
                        .into(),
                ));
            }
            if mode == WorkflowMode::Fixed && self.graph.is_none() {
                return Err(AppError::Validation(
                    "A fixed Workflow requires its complete script graph.".into(),
                ));
            }
            if let Some(graph) = &self.graph {
                if graph.schema_version != 4
                    || graph.nodes.len() > self.max_nodes
                    || (mode == WorkflowMode::Fixed && graph.criteria != self.completion_criteria)
                {
                    return Err(AppError::Validation("Workflow graph must be a bounded schemaVersion 4 script graph with the fixed completion criteria.".into()));
                }
                validate_workflow_graph(graph).map_err(|diagnostics| {
                    let details = diagnostics
                        .iter()
                        .map(|d| format!("{} ({})", d.code, d.path))
                        .collect::<Vec<_>>()
                        .join(", ");
                    AppError::Validation(format!(
                        "Invalid Workflow script graph or validators: {details}"
                    ))
                })?;
            }
        } else if self.graph.is_some() || self.validator.is_some() {
            return Err(AppError::Validation(
                "Script graph and validators require a fixed or adaptive mode.".into(),
            ));
        }
        for (name, value, limit) in [
            ("name", self.name.as_str(), 128),
            ("purpose", self.purpose.as_str(), 4096),
            ("instructions", self.instructions.as_str(), 8192),
        ] {
            if value.trim().is_empty() || value.len() > limit {
                return Err(AppError::Validation(format!(
                    "Workflow {name} must contain 1 to {limit} bytes."
                )));
            }
        }
        if self.completion_criteria.is_empty()
            || self.completion_criteria.len() > 32
            || self
                .completion_criteria
                .iter()
                .any(|criterion| criterion.trim().is_empty() || criterion.len() > 4096)
            || self
                .completion_criteria
                .iter()
                .map(String::len)
                .sum::<usize>()
                > 32768
        {
            return Err(AppError::Validation("Workflow completion criteria require 1 to 32 nonempty items, at most 4096 bytes each and 32768 bytes total.".into()));
        }
        if !(1..=8).contains(&self.max_nodes) {
            return Err(AppError::Validation(
                "Workflow maximum nodes must be between 1 and 8.".into(),
            ));
        }
        Ok(())
    }
}

impl OrchestrationService {
    pub(crate) async fn seed_processes(&self) -> Result<()> {
        let Some(owner) = self.operator_id.as_deref() else {
            return Ok(());
        };
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        for (id, name, purpose, instructions, criterion) in [
            ("analysis", "Analysis", "Understand the request and determine the next useful work.",
             "Inspect the request, Project context and available evidence. Plan only the analysis nodes this Task needs. Identify constraints, gaps and a concrete handoff; do not claim implementation or verification has occurred.",
             "The scope, relevant evidence and next work are clear."),
            ("implementation", "Implementation", "Produce the requested change or deliverable.",
             "Use the request and previous phase evidence to plan bounded implementation nodes. Select existing agents with suitable tools and skills. Preserve constraints and return actual deliverables and evidence for later verification.",
             "The requested phase deliverables and remaining limitations are recorded."),
            ("verification", "Verification", "Check deliverables against the Task's completion criteria.",
             "Plan independent checks suitable for the actual deliverables. Use execution evidence, inspect results and identify concrete defects. Never infer a command passed without its result. Report unmet criteria so the next phase can address them.",
             "Every relevant completion condition has evidence or an explicit unresolved gap."),
            ("general_response", "General response", "Produce a supported answer or written deliverable.",
             "Plan the research, synthesis or writing nodes this request needs. Use supplied evidence or agents with appropriate retrieval tools. Preserve source attribution and flag uncertainty; keep the result focused on the user's request.",
             "The answer addresses the request with supported claims and clear limitations."),
        ] {
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM process_definitions WHERE owner_id=? AND id=?)")
                .bind(owner).bind(id).fetch_one(&mut *tx).await?;
            if exists { continue; }
            let now = chrono::Utc::now().to_rfc3339();
            let definition = ProcessDefinition {
                id: id.into(), version: 1, name: name.into(), purpose: purpose.into(),
                instructions: instructions.into(), completion_criteria: vec![criterion.into()],
                enabled: true, max_nodes: 4, created_at: now.clone(), updated_at: now,
                mode: None, graph: None, validator: None, review_state: approved(),
            };
            insert_definition(&mut tx, owner, &definition).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn process_list(&self, owner: &str) -> Result<Vec<ProcessDefinition>> {
        let mut connection = self.store.pool().acquire().await?;
        process_catalog_in(&mut connection, owner).await
    }

    pub(super) async fn process_approve(
        &self,
        owner: &str,
        id: &str,
        expected: u64,
    ) -> Result<ProcessDefinition> {
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let current: i64 =
            sqlx::query_scalar("SELECT version FROM process_definitions WHERE owner_id=? AND id=?")
                .bind(owner)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
        if current as u64 != expected {
            return Err(AppError::Conflict("process_version_conflict".into()));
        }
        sqlx::query("INSERT OR IGNORE INTO process_approvals(owner_id,process_id,version,approved_at) VALUES(?,?,?,?)")
            .bind(owner).bind(id).bind(current).bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await?;
        let definition = process_catalog_in(&mut tx, owner)
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
        tx.commit().await?;
        Ok(definition)
    }

    pub(super) async fn process_save(
        &self,
        owner: &str,
        id: Option<&str>,
        input: ProcessInput,
    ) -> Result<ProcessDefinition> {
        input.validate()?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let now = chrono::Utc::now().to_rfc3339();
        let (id, version, created_at) = if let Some(id) = id {
            let row = sqlx::query(
                "SELECT version,created_at FROM process_definitions WHERE owner_id=? AND id=?",
            )
            .bind(owner)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
            let current: i64 = row.get("version");
            if input.expected_version != current as u64 {
                return Err(AppError::Conflict("process_version_conflict".into()));
            }
            (
                id.to_owned(),
                current as u64 + 1,
                row.get::<String, _>("created_at"),
            )
        } else {
            if input.expected_version != 0 {
                return Err(AppError::Conflict("process_version_conflict".into()));
            }
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM process_definitions WHERE owner_id=?")
                    .bind(owner)
                    .fetch_one(&mut *tx)
                    .await?;
            if count >= 100 {
                return Err(AppError::Validation(
                    "The Workflow catalog supports up to 100 processes.".into(),
                ));
            }
            (format!("process_{}", uuid::Uuid::new_v4()), 1, now.clone())
        };
        let definition = ProcessDefinition {
            id,
            version,
            name: input.name.trim().into(),
            purpose: input.purpose.trim().into(),
            instructions: input.instructions.trim().into(),
            completion_criteria: input
                .completion_criteria
                .into_iter()
                .map(|criterion| criterion.trim().to_owned())
                .collect(),
            enabled: input.enabled,
            max_nodes: input.max_nodes,
            mode: input.mode,
            validator: input
                .validator
                .or_else(|| input.graph.as_ref().and_then(|g| g.validator.clone())),
            graph: input.graph,
            review_state: if input.mode.is_some() {
                "draft".into()
            } else {
                approved()
            },
            created_at,
            updated_at: now,
        };
        if version == 1 {
            insert_definition(&mut tx, owner, &definition).await?;
        } else {
            sqlx::query(
                "UPDATE process_definitions SET version=?,updated_at=? WHERE owner_id=? AND id=?",
            )
            .bind(version as i64)
            .bind(&definition.updated_at)
            .bind(owner)
            .bind(&definition.id)
            .execute(&mut *tx)
            .await?;
            insert_revision(&mut tx, owner, &definition).await?;
        }
        tx.commit().await?;
        Ok(definition)
    }
}

pub(super) async fn process_catalog_in(
    connection: &mut SqliteConnection,
    owner: &str,
) -> Result<Vec<ProcessDefinition>> {
    let rows=sqlx::query("SELECT r.definition_json, a.approved_at FROM process_definitions p JOIN process_revisions r ON r.owner_id=p.owner_id AND r.process_id=p.id AND r.version=p.version LEFT JOIN process_approvals a ON a.owner_id=p.owner_id AND a.process_id=p.id AND a.version=p.version WHERE p.owner_id=? ORDER BY p.created_at,p.id LIMIT 100")
        .bind(owner).fetch_all(connection).await?;
    rows.into_iter()
        .map(|row| {
            let mut definition: ProcessDefinition =
                serde_json::from_str(&row.get::<String, _>("definition_json"))
                    .map_err(|_| AppError::Agent("Stored Workflow process is invalid.".into()))?;
            if row.get::<Option<String>, _>("approved_at").is_some() {
                definition.review_state = approved();
            }
            Ok(definition)
        })
        .collect()
}

async fn insert_definition(
    connection: &mut SqliteConnection,
    owner: &str,
    definition: &ProcessDefinition,
) -> Result<()> {
    sqlx::query("INSERT INTO process_definitions(owner_id,id,version,created_at,updated_at) VALUES (?,?,?,?,?)")
        .bind(owner).bind(&definition.id).bind(definition.version as i64)
        .bind(&definition.created_at).bind(&definition.updated_at).execute(&mut *connection).await?;
    insert_revision(connection, owner, definition).await
}

async fn insert_revision(
    connection: &mut SqliteConnection,
    owner: &str,
    definition: &ProcessDefinition,
) -> Result<()> {
    let encoded = serde_json::to_string(definition)
        .map_err(|_| AppError::Validation("Workflow process cannot be encoded.".into()))?;
    sqlx::query("INSERT INTO process_revisions(owner_id,process_id,version,definition_json,created_at) VALUES (?,?,?,?,?)")
        .bind(owner).bind(&definition.id).bind(definition.version as i64).bind(encoded)
        .bind(&definition.updated_at).execute(connection).await?;
    Ok(())
}

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(
        json!({"items": state.orchestration.process_list(&owner).await?}),
    ))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(input): Json<ProcessInput>,
) -> std::result::Result<Json<ProcessDefinition>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    state
        .orchestration
        .process_save(&owner, None, input)
        .await
        .map(Json)
        .map_err(api_error)
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(input): Json<ProcessInput>,
) -> std::result::Result<Json<ProcessDefinition>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    state
        .orchestration
        .process_save(&owner, Some(&id), input)
        .await
        .map(Json)
        .map_err(api_error)
}

fn api_error(error: AppError) -> PilotApiError {
    match error {
        AppError::Conflict(code) => PilotApiError::new(
            StatusCode::CONFLICT,
            &code,
            "Workflow changed. Reload it before saving.",
        ),
        other => PilotApiError::Application(other),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ApprovalInput {
    expected_version: u64,
}

pub(crate) async fn approve(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(input): Json<ApprovalInput>,
) -> std::result::Result<Json<ProcessDefinition>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    state
        .orchestration
        .process_approve(&owner, &id, input.expected_version)
        .await
        .map(Json)
        .map_err(api_error)
}
