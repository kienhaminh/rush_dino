//! Preparation of a Task started from an Idea: Rex's questions and the Proposal the
//! operator approves before the Task starts (ADR 0065).
use super::{
    task::{insert_phase, process_catalog_snapshot, validate_project_and_process, TaskCommand},
    AuthenticatedOperator, OrchestrationService, PilotApiError,
};
use crate::state::AppState;
use axum::{extract::State, Extension, Json};
use rushdino_agent::caller::{self, Caller};
use rushdino_common::{orchestration::command_digest, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, SqliteConnection, Transaction};

pub(super) const MAX_QUESTIONS: usize = 3;
const MAX_CONTEXT: usize = 8;
const MAX_ANSWER: usize = 1024;
pub(super) const QUESTION_REASON: &str =
    "Rex asked what is unclear. Answer in Needs you so preparation can continue.";
pub(super) const PROPOSAL_REASON: &str =
    "Rex proposed the task. Approve the proposal to start the Task.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskIdeaInput {
    command_id: String,
    expected_version: u64,
    project_id: String,
    idea: String,
    #[serde(default)]
    context: Vec<ContextRef>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ContextRef {
    pub(super) root: String,
    pub(super) path: String,
}

/// Rex's or the operator's final Proposal; `processId` null lets the planner choose a Workflow.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProposalInput {
    pub(super) title: String,
    pub(super) request: String,
    pub(super) criteria: Vec<String>,
    #[serde(default)]
    pub(super) process_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) changes: Option<String>,
}

impl ProposalInput {
    pub(super) fn validate(&mut self) -> Result<()> {
        for (name, value, limit) in [
            ("title", &mut self.title, 128),
            ("request", &mut self.request, 8192),
        ] {
            *value = value.trim().to_owned();
            if value.is_empty() || value.len() > limit {
                return Err(AppError::Validation(format!(
                    "Proposal {name} must contain 1 to {limit} bytes."
                )));
            }
        }
        self.criteria = self
            .criteria
            .iter()
            .map(|item| item.trim().to_owned())
            .collect();
        if self.criteria.is_empty()
            || self.criteria.len() > 32
            || self
                .criteria
                .iter()
                .any(|item| item.is_empty() || item.len() > 4096)
        {
            return Err(AppError::Validation(
                "Done when requires 1 to 32 nonempty criteria, each at most 4096 bytes.".into(),
            ));
        }
        self.process_id = self
            .process_id
            .take()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if self.process_id.as_ref().is_some_and(|id| id.len() > 128) {
            return Err(AppError::Validation(
                "processId must contain at most 128 bytes.".into(),
            ));
        }
        self.changes = self
            .changes
            .take()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        if self.changes.as_ref().is_some_and(|text| text.len() > 1024) {
            return Err(AppError::Validation(
                "Proposal changes must contain at most 1024 bytes.".into(),
            ));
        }
        Ok(())
    }
}

impl TaskIdeaInput {
    fn validate(&mut self) -> Result<()> {
        super::task::validate_command_id(&self.command_id)?;
        self.idea = self.idea.trim().to_owned();
        self.project_id = self.project_id.trim().to_owned();
        if self.idea.is_empty() || self.idea.len() > 8192 {
            return Err(AppError::Validation(
                "idea must contain 1 to 8192 bytes.".into(),
            ));
        }
        if self.project_id.is_empty() || self.project_id.len() > 128 {
            return Err(AppError::Validation(
                "projectId must contain 1 to 128 bytes.".into(),
            ));
        }
        if self.context.len() > MAX_CONTEXT
            || self
                .context
                .iter()
                .any(|item| item.root.is_empty() || item.path.is_empty() || item.path.len() > 1024)
        {
            return Err(AppError::Validation(
                "context holds at most 8 Library documents, each with a root and a path.".into(),
            ));
        }
        Ok(())
    }
}

/// The Task title shown while Rex prepares: the idea's first line, shortened.
fn title_from_idea(idea: &str) -> String {
    let line = idea.lines().next().unwrap_or(idea).trim();
    if line.chars().count() <= 80 {
        return line.to_owned();
    }
    let cut: String = line.chars().take(79).collect();
    format!("{}…", cut.trim_end())
}

pub(crate) async fn create_idea(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(input): Json<TaskIdeaInput>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    Ok(Json(
        state
            .orchestration
            .create_task_idea(&owner, caller.as_ref(), input)
            .await
            .map_err(super::task::api_error)?,
    ))
}

impl OrchestrationService {
    /// Files a Task from an Idea and starts its Preparation; the same command replays.
    pub(crate) async fn create_task_idea(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        mut input: TaskIdeaInput,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        if let Some(caller) = caller {
            caller.permission_policy.ensure_supported()?;
        }
        input.validate()?;
        caller::bind_project(caller, Some(&input.project_id))?;
        let digest = command_digest(
            "task_idea",
            &(
                &input.project_id,
                &input.idea,
                serde_json::to_value(&input.context).unwrap_or(Value::Null),
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task idea".into()))?;
        if input.expected_version != 0 {
            return Err(AppError::Conflict("version_conflict".into()));
        }
        self.ensure_context(&input.project_id, &input.context)
            .await?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(existing) = sqlx::query("SELECT task_id,create_payload_digest FROM tasks WHERE owner_id=? AND create_command_id=?")
            .bind(owner).bind(&input.command_id).fetch_optional(&mut *tx).await? {
            if existing.get::<String, _>("create_payload_digest") != digest {
                return Err(AppError::Conflict("command_content_conflict".into()));
            }
            let id: String = existing.get("task_id");
            tx.commit().await?;
            let mut task = self.task_get(owner, &id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        validate_project_and_process(&mut tx, owner, &input.project_id, None).await?;
        let origin = super::task::task_origin(&mut tx, caller).await?;
        let id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,preferred_process_id,workflow_selection,state,created_at,updated_at,origin_conversation_id) VALUES(?,?,?,?,0,?,?,'[]',?,NULL,'auto','planning',?,?,?)")
            .bind(&id).bind(owner).bind(&input.command_id).bind(&digest).bind(title_from_idea(&input.idea))
            .bind(&input.idea).bind(&input.project_id).bind(&now).bind(&now).bind(&origin).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO task_preparations(task_id,owner_id,idea,context_json,state,created_at,updated_at) VALUES(?,?,?,?,'reading',?,?)")
            .bind(&id).bind(owner).bind(&input.idea)
            .bind(serde_json::to_string(&input.context).map_err(|_| AppError::Validation("invalid Task context".into()))?)
            .bind(&now).bind(&now).execute(&mut *tx).await?;
        tx.commit().await?;
        self.task_get(owner, &id).await
    }

    fn library(&self) -> rushdino_agent::library::Library {
        rushdino_agent::library::Library::new(self.store.pool().clone(), self.home.clone(), None)
    }

    async fn ensure_context(&self, project: &str, context: &[ContextRef]) -> Result<()> {
        if context.is_empty() {
            return Ok(());
        }
        let roots = self.library().roots(project).await?;
        for item in context {
            let root = rushdino_agent::library::documents::root_by_id(&roots, &item.root)
                .ok_or_else(|| {
                    AppError::Validation(format!("{} is not in this Project's Library.", item.path))
                })?;
            let path = item.path.clone();
            tokio::task::spawn_blocking(move || {
                rushdino_agent::library::documents::read(&root, &path)
            })
            .await
            .map_err(|error| AppError::Agent(format!("document read failed: {error}")))?
            .map_err(|_| {
                AppError::Validation(format!("{} could not be read from the Library.", item.path))
            })?;
        }
        Ok(())
    }

    /// Each named Library document's current text, or why it could not be read.
    pub(super) async fn read_context(&self, project: &str, context: &[ContextRef]) -> Vec<Value> {
        let roots = match self.library().roots(project).await {
            Ok(roots) => roots,
            Err(error) => {
                return context
                    .iter()
                    .map(|item| json!({"path": item.path, "error": error.to_string()}))
                    .collect()
            }
        };
        let mut documents = Vec::with_capacity(context.len());
        for item in context {
            let Some(root) = rushdino_agent::library::documents::root_by_id(&roots, &item.root)
            else {
                documents.push(json!({"path": item.path, "error": "The Library root is gone."}));
                continue;
            };
            let path = item.path.clone();
            let text = tokio::task::spawn_blocking(move || {
                rushdino_agent::library::documents::read(&root, &path)
            })
            .await;
            documents.push(match text {
                Ok(Ok(text)) => {
                    let text: String = text.chars().take(16_384).collect();
                    json!({"path": item.path, "text": text})
                }
                Ok(Err(error)) => json!({"path": item.path, "error": error.to_string()}),
                Err(error) => json!({"path": item.path, "error": error.to_string()}),
            });
        }
        documents
    }

    /// The Preparation of a Task started from an Idea, or `None` for a written Task.
    pub(super) async fn preparation_json(
        connection: &mut SqliteConnection,
        owner: &str,
        id: &str,
    ) -> Result<Option<Value>> {
        let Some(row) =
            sqlx::query("SELECT * FROM task_preparations WHERE owner_id=? AND task_id=?")
                .bind(owner)
                .bind(id)
                .fetch_optional(&mut *connection)
                .await?
        else {
            return Ok(None);
        };
        let parse = |column: &str| -> Value {
            row.get::<Option<String>, _>(column)
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or(Value::Null)
        };
        let calls: Vec<Value> = sqlx::query(
            "SELECT stage,attempt,state,reason,created_at,updated_at FROM task_preparation_calls WHERE owner_id=? AND task_id=? ORDER BY created_at,attempt",
        )
        .bind(owner)
        .bind(id)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .map(|call| {
            json!({
                "stage": call.get::<String, _>("stage"),
                "attempt": call.get::<i64, _>("attempt"),
                "state": call.get::<String, _>("state"),
                "reason": call.get::<Option<String>, _>("reason"),
                "createdAt": call.get::<String, _>("created_at"),
                "updatedAt": call.get::<String, _>("updated_at"),
            })
        })
        .collect();
        Ok(Some(json!({
            "state": row.get::<String, _>("state"),
            "idea": row.get::<String, _>("idea"),
            "context": parse("context_json"),
            "questions": parse("questions_json"),
            "proposal": parse("proposal_json"),
            "approved": parse("approved_json"),
            "calls": calls,
            "askedAt": row.get::<Option<String>, _>("asked_at"),
            "proposedAt": row.get::<Option<String>, _>("proposed_at"),
            "approvedAt": row.get::<Option<String>, _>("approved_at"),
            "createdAt": row.get::<String, _>("created_at"),
            "updatedAt": row.get::<String, _>("updated_at"),
        })))
    }
}

/// The Preparation state of a Task that has not been approved or cancelled.
pub(super) async fn open_preparation(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT state FROM task_preparations WHERE owner_id=? AND task_id=? AND state NOT IN ('approved','cancelled')",
    )
    .bind(owner)
    .bind(task)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Records the operator's answer to, or skip of, one pending Preparation question.
pub(super) async fn answer_question(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    task_state: &str,
    request: &TaskCommand,
    now: &str,
) -> Result<()> {
    let skip = request.skip.unwrap_or(false);
    let row = sqlx::query(
        "SELECT state,questions_json FROM task_preparations WHERE owner_id=? AND task_id=?",
    )
    .bind(owner)
    .bind(task)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::Conflict("task_not_preparing".into()))?;
    if row.get::<String, _>("state") != "asking" || task_state != "needs_attention" {
        return Err(AppError::Conflict("preparation_not_asking".into()));
    }
    let question_id = request
        .question_id
        .as_deref()
        .ok_or_else(|| AppError::Validation("answer requires a questionId.".into()))?;
    let answer = request
        .answer
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match (answer, skip) {
        (Some(_), true) | (None, false) => {
            return Err(AppError::Validation(
                "Give an answer or skip the question, not both.".into(),
            ))
        }
        (Some(text), false) if text.len() > MAX_ANSWER => {
            return Err(AppError::Validation(
                "An answer must contain at most 1024 bytes.".into(),
            ))
        }
        _ => {}
    }
    let mut questions: Vec<Value> =
        serde_json::from_str(&row.get::<String, _>("questions_json"))
            .map_err(|_| AppError::Agent("Stored Preparation questions are invalid.".into()))?;
    let question = questions
        .iter_mut()
        .find(|question| question["id"] == question_id)
        .ok_or_else(|| AppError::NotFound("Preparation question".into()))?;
    if question["state"] != "pending" {
        return Err(AppError::Conflict("question_not_pending".into()));
    }
    question["state"] = json!(if skip { "skipped" } else { "answered" });
    question["answer"] = json!(answer);
    question["answeredAt"] = json!(now);
    let settled = questions
        .iter()
        .all(|question| question["state"] != "pending");
    sqlx::query(
        "UPDATE task_preparations SET questions_json=?,state=?,updated_at=? WHERE owner_id=? AND task_id=?",
    )
    .bind(Value::Array(questions).to_string())
    .bind(if settled { "proposing" } else { "asking" })
    .bind(now)
    .bind(owner)
    .bind(task)
    .execute(&mut **tx)
    .await?;
    if settled {
        sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=?")
            .bind(now).bind(owner).bind(task).execute(&mut **tx).await?;
    } else {
        sqlx::query(
            "UPDATE tasks SET version=version+1,updated_at=? WHERE owner_id=? AND task_id=?",
        )
        .bind(now)
        .bind(owner)
        .bind(task)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Approves the Proposal, edited or not, and starts the Task as `start` does.
pub(super) async fn approve_proposal(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    task_state: &str,
    request: &TaskCommand,
    now: &str,
) -> Result<()> {
    if open_preparation(tx, owner, task).await?.as_deref() != Some("proposed")
        || task_state != "needs_attention"
    {
        return Err(AppError::Conflict("proposal_not_ready".into()));
    }
    let mut proposal = request
        .proposal
        .clone()
        .ok_or_else(|| AppError::Validation("approve requires the proposal to start.".into()))?;
    proposal.validate()?;
    let catalog = process_catalog_snapshot(tx, owner).await?;
    let process = match proposal.process_id.as_deref() {
        Some(id) => {
            let definition = catalog
                .iter()
                .find(|process| process.id == id)
                .cloned()
                .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
            if !definition.available() {
                return Err(AppError::Conflict("preferred_process_disabled".into()));
            }
            Some(definition)
        }
        None => None,
    };
    let criteria = serde_json::to_string(&proposal.criteria)
        .map_err(|_| AppError::Validation("invalid Task criteria".into()))?;
    sqlx::query("UPDATE tasks SET title=?,request=?,criteria_json=?,preferred_process_id=?,workflow_selection=?,state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=?")
        .bind(&proposal.title).bind(&proposal.request).bind(criteria).bind(&proposal.process_id)
        .bind(if process.is_some() { "pinned" } else { "auto" })
        .bind(now).bind(owner).bind(task).execute(&mut **tx).await?;
    sqlx::query("UPDATE task_preparations SET state='approved',approved_json=?,approved_at=?,updated_at=? WHERE owner_id=? AND task_id=?")
        .bind(serde_json::to_string(&proposal).map_err(|_| AppError::Validation("invalid Proposal".into()))?)
        .bind(now).bind(now).bind(owner).bind(task).execute(&mut **tx).await?;
    insert_phase(tx, owner, task, 0, process.as_ref(), &catalog, now).await
}

#[cfg(test)]
#[path = "task_preparation_tests.rs"]
mod tests;
