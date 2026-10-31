//! Project records, folder links and Workflow links: the rules the HTTP routes and the
//! `project.*` commands map to.
use std::path::Path;

use chrono::Utc;
use rushdino_common::orchestration::WorkflowGraph;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFolder {
    pub id: String,
    pub project_id: String,
    pub path: String,
    pub name: String,
    pub created_at: String,
}

pub(crate) async fn project_exists(pool: &SqlitePool, id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
            .bind(id)
            .fetch_one(pool)
            .await?,
    )
}

/// Fails with `NotFound` unless project `id` exists.
pub(crate) async fn ensure_project(pool: &SqlitePool, id: &str) -> Result<()> {
    if project_exists(pool, id).await? {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("project {id} not found")))
    }
}

/// The folders linked to project `id`, oldest first.
pub(crate) async fn list_folders(pool: &SqlitePool, id: &str) -> Result<Vec<ProjectFolder>> {
    let rows = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ?
         ORDER BY created_at ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(folder).collect())
}

fn folder(row: sqlx::sqlite::SqliteRow) -> ProjectFolder {
    ProjectFolder {
        id: row.get("id"),
        project_id: row.get("project_id"),
        path: row.get("path"),
        name: row.get("name"),
        created_at: row.get("created_at"),
    }
}

/// An absolute path to a folder the server can read.
pub(crate) async fn validate_project_folder(path: &str) -> Result<()> {
    if !Path::new(path).is_absolute() {
        return Err(AppError::Validation(
            "Workspace path must be an absolute folder path on the server.".into(),
        ));
    }
    let metadata = tokio::fs::metadata(path).await.map_err(|_| {
        AppError::Validation(
            "Workspace folder is unavailable. Check that it exists and the server can access it."
                .into(),
        )
    })?;
    if !metadata.is_dir() {
        return Err(AppError::Validation(
            "Workspace path must point to a folder, not a file.".into(),
        ));
    }
    let _ = tokio::fs::read_dir(path).await.map_err(|_| {
        AppError::Validation("Workspace folder cannot be read by the server.".into())
    })?;
    Ok(())
}

/// Links `path` to project `id` and indexes it in the Library. Linking a
/// path that is already linked returns the existing link and `false`.
pub(crate) async fn link_folder(
    pool: &SqlitePool,
    data_dir: &Path,
    id: &str,
    path: &str,
    name: Option<String>,
) -> Result<(ProjectFolder, bool)> {
    ensure_project(pool, id).await?;
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err(AppError::Validation("folder path cannot be empty".into()));
    }
    validate_project_folder(&path).await?;
    if let Some(existing) = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ? AND path = ?",
    )
    .bind(id)
    .bind(&path)
    .fetch_optional(pool)
    .await?
    {
        return Ok((folder(existing), false));
    }
    let name = match name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
        Some(custom) => custom,
        None => Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("folder")
            .to_string(),
    };
    let folder_id = format!(
        "fld_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO project_folders (id, project_id, path, name, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&folder_id)
    .bind(id)
    .bind(&path)
    .bind(&name)
    .bind(&now)
    .execute(pool)
    .await?;
    refresh_library(pool, data_dir, id).await;
    Ok((
        ProjectFolder {
            id: folder_id,
            project_id: id.to_owned(),
            path,
            name,
            created_at: now,
        },
        true,
    ))
}

/// Re-indexes the project's Library after its folders changed; a failure
/// is logged and leaves the link in place.
pub(crate) async fn refresh_library(pool: &SqlitePool, data_dir: &Path, id: &str) {
    let library = rushdino_agent::library::Library::new(pool.clone(), data_dir.to_path_buf(), None);
    if let Err(error) = library.refresh_documents(id).await {
        tracing::warn!(project_id = id, %error, "could not refresh Project Library after folder change");
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    /// Its dream raises nothing to the global scope.
    pub isolated: bool,
    pub workflow_count: i64,
    pub pm_agent_id: Option<String>,
    pub pm_session_id: Option<String>,
    pub pm_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProject {
    pub name: String,
    pub description: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectChanges {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: Option<String>,
    pub isolated: Option<bool>,
}

fn project_team(pool: &SqlitePool, data_dir: &Path) -> rushdino_agent::project_team::ProjectTeam {
    rushdino_agent::project_team::ProjectTeam::new(
        std::sync::Arc::new(pool.clone()),
        std::sync::Arc::new(rushdino_agent::AgentManager::new(data_dir.join("agents"))),
    )
}

/// Every Project, most recently changed first, with its coordinator.
pub(crate) async fn list_projects(pool: &SqlitePool) -> Result<Vec<ProjectSummary>> {
    let rows = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.isolated, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count, m.agent_id AS pm_agent_id, m.session_id AS pm_session_id, m.state AS pm_state
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         LEFT JOIN project_pm m ON m.project_id = p.id
         GROUP BY p.id
         ORDER BY p.updated_at DESC, p.created_at DESC",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| ProjectSummary {
            id: r.get("id"),
            name: r.get("name"),
            description: r.get("description"),
            path: r.get("path"),
            isolated: r.get("isolated"),
            workflow_count: r.get("workflow_count"),
            pm_agent_id: r.get("pm_agent_id"),
            pm_session_id: r.get("pm_session_id"),
            pm_state: r.get("pm_state"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
        .collect())
}

/// Links a Project's workspace path as one of its folders, once.
async fn link_workspace_folder(pool: &SqlitePool, id: &str, path: &str, now: &str) {
    if path.is_empty() {
        return;
    }
    let folder_id = format!(
        "fld_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let folder_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace")
        .to_string();
    _ = sqlx::query(
        "INSERT OR IGNORE INTO project_folders (id, project_id, path, name, created_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&folder_id)
    .bind(id)
    .bind(path)
    .bind(&folder_name)
    .bind(now)
    .execute(pool)
    .await;
}

/// Creates a Project; a workspace path must be a readable folder and becomes its first folder.
pub(crate) async fn create_project(
    pool: &SqlitePool,
    data_dir: &Path,
    input: NewProject,
) -> Result<ProjectSummary> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("project name cannot be empty".into()));
    }
    let description = input.description.unwrap_or_default().trim().to_string();
    let path = input.path.unwrap_or_default().trim().to_string();
    if !path.is_empty() {
        validate_project_folder(&path).await?;
    }
    let id = format!(
        "proj_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO projects (id, name, description, path, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&description)
    .bind(&path)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;
    link_workspace_folder(pool, &id, &path, &now).await;
    refresh_library(pool, data_dir, &id).await;
    Ok(ProjectSummary {
        id,
        name,
        description,
        path,
        isolated: false,
        workflow_count: 0,
        pm_agent_id: None,
        pm_session_id: None,
        pm_state: None,
        created_at: now.clone(),
        updated_at: now,
    })
}

/// Changes a Project's name, description, workspace path or isolation.
pub(crate) async fn update_project(
    pool: &SqlitePool,
    data_dir: &Path,
    id: &str,
    changes: ProjectChanges,
) -> Result<ProjectSummary> {
    let project = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.isolated, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         WHERE p.id = ?
         GROUP BY p.id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("project {id} not found")))?;

    let mut name: String = project.get("name");
    let mut description: String = project.get("description");
    let mut path: String = project.get("path");
    let isolated: bool = changes.isolated.unwrap_or_else(|| project.get("isolated"));
    let workflow_count: i64 = project.get("workflow_count");
    let created_at: String = project.get("created_at");

    if let Some(n) = changes.name {
        let trimmed = n.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::Validation("project name cannot be empty".into()));
        }
        name = trimmed;
    }
    if let Some(d) = changes.description {
        description = d.trim().to_string();
    }
    if let Some(p) = changes.path {
        let next_path = p.trim().to_string();
        if !next_path.is_empty() && next_path != path {
            validate_project_folder(&next_path).await?;
        }
        path = next_path;
    }
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE projects SET name = ?, description = ?, path = ?, isolated = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(&name)
    .bind(&description)
    .bind(&path)
    .bind(isolated)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    link_workspace_folder(pool, id, &path, &now).await;
    refresh_library(pool, data_dir, id).await;
    let pm = project_team(pool, data_dir).pm(id).await?;
    Ok(ProjectSummary {
        id: id.to_owned(),
        name,
        description,
        path,
        isolated,
        workflow_count,
        pm_agent_id: pm.as_ref().map(|p| p.agent_id.clone()),
        pm_session_id: pm.as_ref().map(|p| p.session_id.clone()),
        pm_state: pm.map(|p| p.state),
        created_at,
        updated_at: now,
    })
}

/// A Project with its folders, coordinator, Workflows, conversations and recent activity.
pub(crate) async fn project_detail(
    pool: &SqlitePool,
    data_dir: &Path,
    engine: &rushdino_agent::AgentEngine,
    id: &str,
) -> Result<Value> {
    let row = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.isolated, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         WHERE p.id = ?
         GROUP BY p.id",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("project {id} not found")))?;
    let folders = list_folders(pool, id).await?;
    let pm = project_team(pool, data_dir).pm(id).await?;
    let project = json!({
        "id": row.get::<String, _>("id"),
        "name": row.get::<String, _>("name"),
        "description": row.get::<String, _>("description"),
        "path": row.get::<String, _>("path"),
        "isolated": row.get::<bool, _>("isolated"),
        "workflowCount": row.get::<i64, _>("workflow_count"),
        "pmAgentId": pm.as_ref().map(|p| &p.agent_id),
        "pmSessionId": pm.as_ref().map(|p| &p.session_id),
        "pmState": pm.as_ref().map(|p| &p.state),
        "folders": folders,
        "createdAt": row.get::<String, _>("created_at"),
        "updatedAt": row.get::<String, _>("updated_at"),
    });
    let workflows = project_workflows(pool, id).await?;
    let conversations = engine
        .list_project_conversations(rushdino_common::models::LOCAL_CONVERSATION_OWNER_ID, id)
        .await?;
    let activity = project_activity(pool, id).await?;
    Ok(json!({
        "project": project,
        "workflows": workflows,
        "conversations": conversations,
        "activity": activity,
    }))
}

/// The Workflows linked to Project `id`, newest link first.
async fn project_workflows(pool: &SqlitePool, id: &str) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT w.work_id, w.conversation_id, w.state, w.reason, w.work_version,
                w.revision_id, w.created_at, w.updated_at, g.graph_json
         FROM works w
         JOIN workflow_revisions g ON g.revision_id = w.revision_id
         JOIN project_workflows pw ON pw.work_id = w.work_id
         WHERE pw.project_id = ?
         ORDER BY pw.created_at DESC, w.work_id",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let graph_json: String = r.get("graph_json");
            let graph: WorkflowGraph = serde_json::from_str(&graph_json).ok()?;
            Some(json!({
                "workflowId": r.get::<String, _>("work_id"),
                "objective": graph.objective,
                "state": r.get::<String, _>("state"),
                "reason": r.get::<String, _>("reason"),
                "workflowVersion": r.get::<i64, _>("work_version"),
                "revisionId": r.get::<String, _>("revision_id"),
                "conversationId": r.get::<Option<String>, _>("conversation_id"),
                "createdAt": r.get::<String, _>("created_at"),
                "updatedAt": r.get::<String, _>("updated_at"),
            }))
        })
        .collect())
}

/// The Workflows of an existing Project.
pub(crate) async fn list_project_workflows(pool: &SqlitePool, id: &str) -> Result<Vec<Value>> {
    ensure_project(pool, id).await?;
    project_workflows(pool, id).await
}

/// Links an existing Workflow to an existing Project, once.
pub(crate) async fn link_workflow(pool: &SqlitePool, id: &str, workflow_id: &str) -> Result<()> {
    ensure_project(pool, id).await?;
    let workflow_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE work_id = ?)")
            .bind(workflow_id)
            .fetch_one(pool)
            .await?;
    if !workflow_exists {
        return Err(AppError::NotFound(format!(
            "Workflow {workflow_id} not found"
        )));
    }
    sqlx::query(
        "INSERT OR IGNORE INTO project_workflows (project_id, work_id, created_at) VALUES (?, ?, ?)",
    )
    .bind(id)
    .bind(workflow_id)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn unlink_workflow(pool: &SqlitePool, id: &str, workflow_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM project_workflows WHERE project_id = ? AND work_id = ?")
        .bind(id)
        .bind(workflow_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Recent runs in the project's bound conversations, Workflow or not, with
/// the command task a run carries and its execution counts.
async fn project_activity(pool: &sqlx::SqlitePool, project_id: &str) -> Result<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT r.id, COALESCE(rp.origin_conversation_id,r.conversation_id) AS conversation_id, r.kind, r.state, r.title, r.created_at, r.completed_at,
                r.trace_id, t.id AS task_id,
                (SELECT COUNT(*) FROM command_executions x WHERE x.task_id = t.id) AS total,
                (SELECT COUNT(*) FROM command_executions x WHERE x.task_id = t.id
                 AND x.state IN ('queued', 'running', 'cancel_requested')) AS running,
                (SELECT COUNT(*) FROM command_executions x WHERE x.task_id = t.id
                 AND x.state IN ('failed', 'expired')) AS failed,
                (SELECT COUNT(*) FROM command_executions x WHERE x.task_id = t.id
                 AND x.state = 'unknown') AS unknown,
                (SELECT COUNT(*) FROM command_executions x WHERE x.task_id = t.id
                 AND x.cleanup = 'unconfirmed') AS unconfirmed
         FROM runtime_runs r
         JOIN conversations c ON c.id = r.conversation_id
         LEFT JOIN command_tasks t ON t.run_id = r.id
         LEFT JOIN runtime_run_projects rp ON rp.run_id = r.id
         WHERE COALESCE(rp.project_id,c.project_id) = ?
         ORDER BY r.created_at DESC
         LIMIT 50",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let task_id = r.get::<Option<String>, _>("task_id");
            let executions = task_id.as_ref().map(|_| {
                json!({
                    "total": r.get::<i64, _>("total"),
                    "running": r.get::<i64, _>("running"),
                    "failed": r.get::<i64, _>("failed"),
                    "unknown": r.get::<i64, _>("unknown"),
                    "cleanupUnconfirmed": r.get::<i64, _>("unconfirmed"),
                })
            });
            json!({
                "id": r.get::<String, _>("id"),
                "conversationId": r.get::<String, _>("conversation_id"),
                "kind": r.get::<String, _>("kind"),
                "state": r.get::<String, _>("state"),
                "title": r.get::<String, _>("title"),
                "createdAt": r.get::<String, _>("created_at"),
                "completedAt": r.get::<Option<String>, _>("completed_at"),
                "traceId": r.get::<Option<String>, _>("trace_id"),
                "taskId": task_id,
                "executions": executions,
            })
        })
        .collect())
}

/// The Project `id_or_name` names: an exact ID first, then a unique exact name.
pub(crate) async fn resolve_project(pool: &SqlitePool, id_or_name: &str) -> Result<String> {
    if project_exists(pool, id_or_name).await? {
        return Ok(id_or_name.to_owned());
    }
    let named: Vec<String> =
        sqlx::query_scalar("SELECT id FROM projects WHERE name = ? ORDER BY id")
            .bind(id_or_name)
            .fetch_all(pool)
            .await?;
    match named.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(AppError::NotFound(format!(
            "no project has the ID or name '{id_or_name}'"
        ))),
        ids => Err(AppError::Validation(format!(
            "several projects are named '{id_or_name}'; pass one ID: {}",
            ids.join(", ")
        ))),
    }
}
