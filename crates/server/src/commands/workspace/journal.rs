//! The durable journal of one `workspace.integrate`: every path in apply
//! order with its state, mirrored into the invocation's recorded effect so
//! an unsettled receipt shows exactly which files were written.
use std::path::PathBuf;

use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
use rushdino_security::workspace_fs::{FsError, WorkspaceRoot};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::commands::{task::now, TaskStore};

const MAX_LISTED: usize = 200;

#[derive(Clone)]
pub(crate) struct Step {
    pub path: String,
    pub change: String,
    pub base_digest: Option<String>,
    pub new_digest: Option<String>,
    pub state: &'static str,
    pub phase: Option<&'static str>,
    pub reason: Option<String>,
    pub current_digest: Option<String>,
    pub created_dirs: Vec<String>,
}

impl Step {
    pub fn planned(
        path: String,
        change: String,
        base_digest: Option<String>,
        new_digest: Option<String>,
    ) -> Self {
        Self {
            path,
            change,
            base_digest,
            new_digest,
            state: "pending",
            phase: None,
            reason: None,
            current_digest: None,
            created_dirs: Vec::new(),
        }
    }

    pub fn conflict(&mut self, phase: &'static str, reason: &str, current: Option<String>) {
        self.state = "conflict";
        self.phase = Some(phase);
        self.reason = Some(reason.to_owned());
        self.current_digest = current;
    }

    /// Whether the target now holds this step's outcome, from its bytes.
    pub fn observe(&mut self, root: Option<&WorkspaceRoot>) {
        let current = root.map(|root| {
            root.relative(&self.path)
                .and_then(|rel| root.read(&rel))
                .map(|read| Some(read.digest))
                .or_else(|error| match error {
                    FsError::NotFound(_) => Ok(None),
                    error => Err(error),
                })
        });
        match current {
            Some(Ok(current)) => {
                self.state = if current == self.new_digest {
                    "applied"
                } else if current == self.base_digest {
                    "not_applied"
                } else {
                    "unknown"
                };
                self.current_digest = current;
            }
            _ => self.state = "unknown",
        }
    }
}

pub(crate) struct Header {
    pub task_id: String,
    pub request_id: String,
    pub invocation_id: String,
    pub workspace_id: String,
    pub target_workspace_id: String,
    pub base_snapshot_id: String,
    pub diff_artifact_id: String,
}

pub(crate) struct Journal {
    pool: std::sync::Arc<SqlitePool>,
    pub id: String,
    pub header: Header,
    pub steps: Vec<Step>,
}

impl Journal {
    pub fn effect(&self) -> Value {
        json!({
            "kind": "workspace_integrate",
            "integrationId": self.id,
            "workspaceId": self.header.workspace_id,
            "targetWorkspaceId": self.header.target_workspace_id,
            "diffArtifactId": self.header.diff_artifact_id,
            "steps": self.steps.iter().map(|s| json!({"path": s.path, "change": s.change, "state": s.state})).collect::<Vec<_>>(),
        })
    }

    /// The full journal, stored as the integration's artifact.
    pub fn document(&self, state: &str) -> Value {
        json!({
            "integrationId": self.id,
            "workspaceId": self.header.workspace_id,
            "targetWorkspaceId": self.header.target_workspace_id,
            "baseSnapshotId": self.header.base_snapshot_id,
            "diffArtifactId": self.header.diff_artifact_id,
            "state": state,
            "steps": self.steps.iter().map(|s| json!({
                "path": s.path,
                "change": s.change,
                "state": s.state,
                "phase": s.phase,
                "reason": s.reason,
                "baseDigest": s.base_digest,
                "newDigest": s.new_digest,
                "currentDigest": s.current_digest,
                "createdDirs": s.created_dirs,
            })).collect::<Vec<_>>(),
        })
    }

    /// What the caller sees: applied, already present, conflicting, not
    /// attempted and unobservable paths.
    pub fn summary(&self, state: &str, artifact: Value) -> Value {
        let of = |wanted: &'static str| self.steps.iter().filter(move |s| s.state == wanted);
        let listed = |items: Vec<Value>| items.into_iter().take(MAX_LISTED).collect::<Vec<_>>();
        let applied: Vec<Value> = of("applied")
            .map(|s| json!({"path": s.path, "change": s.change, "oldDigest": s.base_digest, "newDigest": s.new_digest, "createdDirs": s.created_dirs}))
            .collect();
        let already: Vec<Value> = of("already_applied").map(|s| json!(s.path)).collect();
        let conflicts: Vec<Value> = of("conflict")
            .map(|s| json!({"path": s.path, "change": s.change, "reason": s.reason, "phase": s.phase, "baseDigest": s.base_digest, "newDigest": s.new_digest, "currentDigest": s.current_digest}))
            .collect();
        let not_applied: Vec<Value> = of("not_applied").map(|s| json!(s.path)).collect();
        let unknown: Vec<Value> = of("unknown")
            .map(|s| json!({"path": s.path, "change": s.change, "baseDigest": s.base_digest, "newDigest": s.new_digest, "currentDigest": s.current_digest}))
            .collect();
        let counts = json!({
            "applied": applied.len(),
            "alreadyApplied": already.len(),
            "conflicts": conflicts.len(),
            "notApplied": not_applied.len(),
            "unknown": unknown.len(),
        });
        let truncated = [&applied, &already, &conflicts, &not_applied, &unknown]
            .iter()
            .any(|list| list.len() > MAX_LISTED);
        json!({
            "integrationId": self.id,
            "workspaceId": self.header.workspace_id,
            "targetWorkspaceId": self.header.target_workspace_id,
            "baseSnapshotId": self.header.base_snapshot_id,
            "diffArtifactId": self.header.diff_artifact_id,
            "state": state,
            "applied": listed(applied),
            "alreadyApplied": listed(already),
            "conflicts": listed(conflicts),
            "notApplied": listed(not_applied),
            "unknown": listed(unknown),
            "counts": counts,
            "truncated": truncated,
            "journalArtifact": artifact,
        })
    }

    /// Records the plan and the invocation's effect together, before any write.
    pub async fn create(
        pool: std::sync::Arc<SqlitePool>,
        header: Header,
        steps: Vec<Step>,
    ) -> Result<Self, sqlx::Error> {
        let journal = Self {
            pool,
            id: format!("wsi_{}", uuid::Uuid::new_v4().simple()),
            header,
            steps,
        };
        let at = now();
        let mut tx = journal.pool.begin().await?;
        sqlx::query(
            "INSERT INTO command_workspace_integrations (id, task_id, request_id, invocation_id, \
             workspace_id, target_workspace_id, base_snapshot_id, diff_artifact_id, state, created_at, \
             updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'applying', ?, ?)",
        )
        .bind(&journal.id)
        .bind(&journal.header.task_id)
        .bind(&journal.header.request_id)
        .bind(&journal.header.invocation_id)
        .bind(&journal.header.workspace_id)
        .bind(&journal.header.target_workspace_id)
        .bind(&journal.header.base_snapshot_id)
        .bind(&journal.header.diff_artifact_id)
        .bind(&at)
        .bind(&at)
        .execute(&mut *tx)
        .await?;
        for (seq, step) in journal.steps.iter().enumerate() {
            sqlx::query(
                "INSERT INTO command_workspace_integration_files (integration_id, seq, path, change, \
                 base_digest, new_digest, state, phase, reason, current_digest, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&journal.id)
            .bind(seq as i64 + 1)
            .bind(&step.path)
            .bind(&step.change)
            .bind(&step.base_digest)
            .bind(&step.new_digest)
            .bind(step.state)
            .bind(step.phase)
            .bind(&step.reason)
            .bind(&step.current_digest)
            .bind(&at)
            .execute(&mut *tx)
            .await?;
        }
        journal.write_effect(&mut tx).await?;
        tx.commit().await?;
        Ok(journal)
    }

    async fn write_effect(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE command_invocations SET effect = ? WHERE task_id = ? AND request_id = ? \
             AND state = 'admitted'",
        )
        .bind(self.effect().to_string())
        .bind(&self.header.task_id)
        .bind(&self.header.request_id)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Persists step `index` as it now stands.
    pub async fn save(&self, index: usize) -> Result<(), sqlx::Error> {
        let step = &self.steps[index];
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE command_workspace_integration_files SET state = ?, phase = ?, reason = ?, \
             current_digest = ?, created_dirs = ?, updated_at = ? WHERE integration_id = ? AND seq = ?",
        )
        .bind(step.state)
        .bind(step.phase)
        .bind(&step.reason)
        .bind(&step.current_digest)
        .bind(json!(step.created_dirs).to_string())
        .bind(now())
        .bind(&self.id)
        .bind(index as i64 + 1)
        .execute(&mut *tx)
        .await?;
        self.write_effect(&mut tx).await?;
        tx.commit().await
    }

    pub async fn finish(&self, state: &str) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        for (index, step) in self.steps.iter().enumerate() {
            sqlx::query(
                "UPDATE command_workspace_integration_files SET state = ?, current_digest = ?, \
                 updated_at = ? WHERE integration_id = ? AND seq = ? AND state <> ?",
            )
            .bind(step.state)
            .bind(&step.current_digest)
            .bind(now())
            .bind(&self.id)
            .bind(index as i64 + 1)
            .bind(step.state)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE command_workspace_integrations SET state = ?, updated_at = ? WHERE id = ?",
        )
        .bind(state)
        .bind(now())
        .bind(&self.id)
        .execute(&mut *tx)
        .await?;
        self.write_effect(&mut tx).await?;
        tx.commit().await
    }

    async fn load(
        pool: std::sync::Arc<SqlitePool>,
        row: &sqlx::sqlite::SqliteRow,
    ) -> Result<Self, sqlx::Error> {
        let id: String = row.get("id");
        let steps = sqlx::query(
            "SELECT path, change, base_digest, new_digest, state, phase, reason, current_digest, \
             created_dirs FROM command_workspace_integration_files WHERE integration_id = ? ORDER BY seq",
        )
        .bind(&id)
        .fetch_all(pool.as_ref())
        .await?
        .into_iter()
        .map(|step| Step {
            path: step.get("path"),
            change: step.get("change"),
            base_digest: step.get("base_digest"),
            new_digest: step.get("new_digest"),
            state: state_label(&step.get::<String, _>("state")),
            phase: match step.get::<Option<String>, _>("phase").as_deref() {
                Some("preflight") => Some("preflight"),
                Some("apply") => Some("apply"),
                _ => None,
            },
            reason: step.get("reason"),
            current_digest: step.get("current_digest"),
            created_dirs: serde_json::from_str(&step.get::<String, _>("created_dirs"))
                .unwrap_or_default(),
        })
        .collect();
        Ok(Self {
            pool,
            id,
            header: Header {
                task_id: row.get("task_id"),
                request_id: row.get("request_id"),
                invocation_id: row.get("invocation_id"),
                workspace_id: row.get("workspace_id"),
                target_workspace_id: row.get("target_workspace_id"),
                base_snapshot_id: row.get("base_snapshot_id"),
                diff_artifact_id: row.get("diff_artifact_id"),
            },
            steps,
        })
    }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "pending" => "pending",
        "applying" => "applying",
        "applied" => "applied",
        "already_applied" => "already_applied",
        "conflict" => "conflict",
        "not_applied" => "not_applied",
        _ => "unknown",
    }
}

/// The failure an interrupted integration settles with.
pub(crate) fn interrupted(summary: Value) -> CommandError {
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "the integration was interrupted; details list the files it wrote, nothing was rolled back",
    )
    .with_details(summary)
}

/// Integrations a previous server left applying: each unfinished step is
/// resolved from the target's bytes, nothing is written again, and an
/// unsettled receipt settles with the applied prefix.
pub(crate) async fn recover(
    pool: std::sync::Arc<SqlitePool>,
    tasks: &TaskStore,
    protected: &[PathBuf],
) -> Result<usize, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT i.*, f.path AS target_path FROM command_workspace_integrations i \
         LEFT JOIN command_tasks t ON t.id = i.task_id \
         LEFT JOIN project_folders f ON f.id = i.target_workspace_id AND f.project_id = t.project_id \
         WHERE i.state = 'applying'",
    )
    .fetch_all(pool.as_ref())
    .await?;
    let count = rows.len();
    for row in rows {
        let mut journal = Journal::load(pool.clone(), &row).await?;
        let target: Option<String> = row.get("target_path");
        let protected = protected.to_vec();
        let steps = journal.steps.clone();
        let steps = tokio::task::spawn_blocking(move || {
            let root =
                target.and_then(|path| WorkspaceRoot::open(&PathBuf::from(path), &protected).ok());
            steps
                .into_iter()
                .map(|mut step| {
                    match step.state {
                        "pending" => step.state = "not_applied",
                        "applying" => step.observe(root.as_ref()),
                        _ => {}
                    }
                    step
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        if steps.len() == journal.steps.len() {
            journal.steps = steps;
        }
        let summary = journal.summary("interrupted", Value::Null);
        let mut result = CommandResult::failed(
            Some("workspace.integrate".to_owned()),
            Some(1),
            Some(journal.header.request_id.clone()),
            interrupted(summary),
        );
        result.invocation_id = Some(journal.header.invocation_id.clone());
        journal.finish("interrupted").await?;
        tasks
            .settle_invocation(&journal.header.task_id, &journal.header.request_id, &result)
            .await;
        tracing::warn!(integration = %journal.id, "settled an interrupted workspace integration");
    }
    Ok(count)
}
