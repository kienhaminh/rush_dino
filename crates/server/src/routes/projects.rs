use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use rushdino_common::{
    models::LOCAL_CONVERSATION_OWNER_ID, orchestration::PlanGraph, AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use super::project_limits::{self, CapOverrides};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub plan_count: i64,
    pub pm_agent_id: Option<String>,
    pub pm_state: Option<String>,
    pub daily_usd_cap: Option<f64>,
    pub daily_tokens_cap: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFolder {
    pub id: String,
    pub project_id: String,
    pub path: String,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRequest {
    pub name: String,
    pub description: Option<String>,
    pub path: Option<String>,
    #[serde(flatten)]
    pub caps: CapOverrides,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub path: Option<String>,
    #[serde(flatten)]
    pub caps: CapOverrides,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPlanRequest {
    pub plan_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddFolderRequest {
    pub path: String,
    pub name: Option<String>,
}

pub async fn list_projects(State(state): State<AppState>) -> Result<Json<Value>> {
    let pool = state.pool();
    let rows = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count, l.daily_usd, l.daily_tokens, m.agent_id AS pm_agent_id, m.state AS pm_state
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         LEFT JOIN project_limits l ON l.project_id = p.id
         LEFT JOIN project_pm m ON m.project_id = p.id
         GROUP BY p.id
         ORDER BY p.updated_at DESC, p.created_at DESC",
    )
    .fetch_all(pool.as_ref())
    .await?;

    let items: Vec<ProjectSummary> = rows
        .into_iter()
        .map(|r| ProjectSummary {
            id: r.get("id"),
            name: r.get("name"),
            description: r.get("description"),
            path: r.get("path"),
            plan_count: r.get("workflow_count"),
            pm_agent_id: r.get("pm_agent_id"),
            pm_state: r.get("pm_state"),
            daily_usd_cap: r.get("daily_usd"),
            daily_tokens_cap: r.get("daily_tokens"),
            created_at: r.get("created_at"),
            updated_at: r.get("updated_at"),
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<(StatusCode, Json<ProjectSummary>)> {
    let name = payload.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::Validation("project name cannot be empty".into()));
    }
    payload.caps.validate()?;
    let description = payload.description.unwrap_or_default().trim().to_string();
    let path = payload.path.unwrap_or_default().trim().to_string();
    let id = format!(
        "proj_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
    );
    let now = Utc::now().to_rfc3339();
    let pool = state.pool();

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
    .execute(pool.as_ref())
    .await?;

    if !path.is_empty() {
        let folder_id = format!(
            "fld_{}",
            &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
        );
        let folder_name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();
        _ = sqlx::query(
            "INSERT OR IGNORE INTO project_folders (id, project_id, path, name, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&folder_id)
        .bind(&id)
        .bind(&path)
        .bind(&folder_name)
        .bind(&now)
        .execute(pool.as_ref())
        .await;
    }

    let (daily_usd_cap, daily_tokens_cap) =
        project_limits::store(pool.as_ref(), &id, &payload.caps).await?;
    let pm = project_team(&state).ensure_pm(&id).await?;
    let item = ProjectSummary {
        id,
        name,
        description,
        path,
        plan_count: 0,
        pm_agent_id: Some(pm.agent_id),
        pm_state: Some(pm.state),
        daily_usd_cap,
        daily_tokens_cap,
        created_at: now.clone(),
        updated_at: now,
    };

    Ok((StatusCode::CREATED, Json(item)))
}

pub async fn get_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let row = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         WHERE p.id = ?
         GROUP BY p.id",
    )
    .bind(&id)
    .fetch_optional(pool.as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("project {id} not found")))?;

    let folder_rows = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ?
         ORDER BY created_at ASC",
    )
    .bind(&id)
    .fetch_all(pool.as_ref())
    .await?;

    let folders: Vec<ProjectFolder> = folder_rows
        .into_iter()
        .map(|r| ProjectFolder {
            id: r.get("id"),
            project_id: r.get("project_id"),
            path: r.get("path"),
            name: r.get("name"),
            created_at: r.get("created_at"),
        })
        .collect();

    let (daily_usd_cap, daily_tokens_cap) = project_limits::load(pool.as_ref(), &id).await?;
    let pm = project_team(&state).pm(&id).await?;
    let project = json!({
        "id": row.get::<String, _>("id"),
        "name": row.get::<String, _>("name"),
        "description": row.get::<String, _>("description"),
        "path": row.get::<String, _>("path"),
        "planCount": row.get::<i64, _>("workflow_count"),
        "pmAgentId": pm.as_ref().map(|p| &p.agent_id),
        "pmState": pm.as_ref().map(|p| &p.state),
        "dailyUsdCap": daily_usd_cap,
        "dailyTokensCap": daily_tokens_cap,
        "folders": folders,
        "createdAt": row.get::<String, _>("created_at"),
        "updatedAt": row.get::<String, _>("updated_at"),
    });

    let plan_rows = sqlx::query(
        "SELECT w.work_id, w.conversation_id, w.state, w.reason, w.work_version,
                w.revision_id, w.created_at, w.updated_at, g.graph_json
         FROM works w
         JOIN workflow_revisions g ON g.revision_id = w.revision_id
         JOIN project_workflows pw ON pw.work_id = w.work_id
         WHERE pw.project_id = ?
         ORDER BY pw.created_at DESC, w.work_id",
    )
    .bind(&id)
    .fetch_all(pool.as_ref())
    .await?;

    let plans: Vec<Value> = plan_rows
        .into_iter()
        .filter_map(|r| {
            let graph_json: String = r.get("graph_json");
            let graph: PlanGraph = serde_json::from_str(&graph_json).ok()?;
            Some(json!({
                "planId": r.get::<String, _>("work_id"),
                "objective": graph.objective,
                "state": r.get::<String, _>("state"),
                "reason": r.get::<String, _>("reason"),
                "planVersion": r.get::<i64, _>("work_version"),
                "revisionId": r.get::<String, _>("revision_id"),
                "conversationId": r.get::<Option<String>, _>("conversation_id"),
                "createdAt": r.get::<String, _>("created_at"),
                "updatedAt": r.get::<String, _>("updated_at"),
            }))
        })
        .collect();

    let engine = state.engine()?;
    let conversations = engine
        .list_project_conversations(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    let activity = project_activity(pool.as_ref(), &id).await?;

    Ok(Json(json!({
        "project": project,
        "plans": plans,
        "conversations": conversations,
        "activity": activity,
    })))
}

/// Recent runs in the project's bound conversations, Plan or not, with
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

async fn ensure_project(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(id)
        .fetch_one(pool)
        .await?;
    if exists {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("project {id} not found")))
    }
}

pub async fn list_project_conversations(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    ensure_project(state.pool().as_ref(), &id).await?;
    let items = state
        .engine()?
        .list_project_conversations(LOCAL_CONVERSATION_OWNER_ID, &id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

fn project_team(state: &AppState) -> rushdino_agent::project_team::ProjectTeam {
    rushdino_agent::project_team::ProjectTeam::new(
        state.pool(),
        std::sync::Arc::new(rushdino_agent::AgentManager::new(
            state.config().data_dir.join("agents"),
        )),
    )
}

pub async fn ensure_project_pm(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pm = project_team(&state).ensure_pm(&id).await?;
    Ok(Json(json!(pm)))
}

pub async fn update_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateProjectRequest>,
) -> Result<Json<ProjectSummary>> {
    payload.caps.validate()?;
    let pool = state.pool();
    let project = sqlx::query(
        "SELECT p.id, p.name, p.description, p.path, p.created_at, p.updated_at,
                COUNT(pw.work_id) as workflow_count
         FROM projects p
         LEFT JOIN project_workflows pw ON pw.project_id = p.id
         WHERE p.id = ?
         GROUP BY p.id",
    )
    .bind(&id)
    .fetch_optional(pool.as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("project {id} not found")))?;

    let mut name: String = project.get("name");
    let mut description: String = project.get("description");
    let mut path: String = project.get("path");
    let plan_count: i64 = project.get("workflow_count");
    let created_at: String = project.get("created_at");

    if let Some(n) = payload.name {
        let trimmed = n.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::Validation("project name cannot be empty".into()));
        }
        name = trimmed;
    }
    if let Some(d) = payload.description {
        description = d.trim().to_string();
    }
    if let Some(p) = payload.path {
        path = p.trim().to_string();
    }
    let now = Utc::now().to_rfc3339();

    sqlx::query(
        "UPDATE projects SET name = ?, description = ?, path = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&name)
    .bind(&description)
    .bind(&path)
    .bind(&now)
    .bind(&id)
    .execute(pool.as_ref())
    .await?;

    if !path.is_empty() {
        let folder_id = format!(
            "fld_{}",
            &uuid::Uuid::new_v4().to_string().replace('-', "")[..16]
        );
        let folder_name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace")
            .to_string();
        _ = sqlx::query(
            "INSERT OR IGNORE INTO project_folders (id, project_id, path, name, created_at)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&folder_id)
        .bind(&id)
        .bind(&path)
        .bind(&folder_name)
        .bind(&now)
        .execute(pool.as_ref())
        .await;
    }

    let (daily_usd_cap, daily_tokens_cap) =
        project_limits::store(pool.as_ref(), &id, &payload.caps).await?;
    let pm = project_team(&state).pm(&id).await?;
    Ok(Json(ProjectSummary {
        id,
        name,
        description,
        path,
        plan_count,
        pm_agent_id: pm.as_ref().map(|p| p.agent_id.clone()),
        pm_state: pm.map(|p| p.state),
        daily_usd_cap,
        daily_tokens_cap,
        created_at,
        updated_at: now,
    }))
}

pub async fn delete_project(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id WHERE p.project_id=? AND r.state NOT IN ('completed','failed','aborted') UNION ALL SELECT 1 FROM work_project_context p JOIN works w ON w.work_id=p.work_id WHERE p.project_id=? AND w.state NOT IN ('completed','failed','cancelled'))")
        .bind(&id).bind(&id).fetch_one(&mut *tx).await?;
    if active {
        return Err(AppError::Conflict(
            "Stop this Project's active runs and Plans before deleting it".into(),
        ));
    }
    let members: Vec<String> = sqlx::query_scalar(
        "SELECT agent_id FROM project_team_members WHERE project_id=? ORDER BY role",
    )
    .bind(&id)
    .fetch_all(&mut *tx)
    .await?;
    let result = sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }
    sqlx::query("DELETE FROM library_fts WHERE project_id = ?")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let agents =
        rushdino_agent::agent_manager::AgentManager::new(state.config().data_dir.join("agents"));
    for agent in members {
        agents.delete(&agent)?;
    }
    Ok(Json(json!({ "ok": true })))
}

pub async fn list_project_folders(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(&id)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }

    let rows = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ?
         ORDER BY created_at ASC",
    )
    .bind(&id)
    .fetch_all(pool.as_ref())
    .await?;

    let items: Vec<ProjectFolder> = rows
        .into_iter()
        .map(|r| ProjectFolder {
            id: r.get("id"),
            project_id: r.get("project_id"),
            path: r.get("path"),
            name: r.get("name"),
            created_at: r.get("created_at"),
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}

pub async fn add_project_folder(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AddFolderRequest>,
) -> Result<(StatusCode, Json<ProjectFolder>)> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(&id)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }

    let path = payload.path.trim().to_string();
    if path.is_empty() {
        return Err(AppError::Validation("folder path cannot be empty".into()));
    }

    // Check if already exists for this project
    if let Some(existing) = sqlx::query(
        "SELECT id, project_id, path, name, created_at
         FROM project_folders
         WHERE project_id = ? AND path = ?",
    )
    .bind(&id)
    .bind(&path)
    .fetch_optional(pool.as_ref())
    .await?
    {
        return Ok((
            StatusCode::OK,
            Json(ProjectFolder {
                id: existing.get("id"),
                project_id: existing.get("project_id"),
                path: existing.get("path"),
                name: existing.get("name"),
                created_at: existing.get("created_at"),
            }),
        ));
    }

    let name = match payload
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
    {
        Some(custom) => custom,
        None => std::path::Path::new(&path)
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
    .bind(&id)
    .bind(&path)
    .bind(&name)
    .bind(&now)
    .execute(pool.as_ref())
    .await?;

    let folder = ProjectFolder {
        id: folder_id,
        project_id: id,
        path,
        name,
        created_at: now,
    };

    Ok((StatusCode::CREATED, Json(folder)))
}

pub async fn delete_project_folder(
    Path((id, folder_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let res = sqlx::query("DELETE FROM project_folders WHERE project_id = ? AND id = ?")
        .bind(&id)
        .bind(&folder_id)
        .execute(pool.as_ref())
        .await?;

    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("folder {folder_id} not found")));
    }

    Ok(Json(json!({ "ok": true })))
}

pub async fn list_project_plans(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
        .bind(&id)
        .fetch_one(pool.as_ref())
        .await?;
    if !exists {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }

    let rows = sqlx::query(
        "SELECT w.work_id, w.conversation_id, w.state, w.reason, w.work_version,
                w.revision_id, w.created_at, w.updated_at, g.graph_json
         FROM works w
         JOIN workflow_revisions g ON g.revision_id = w.revision_id
         JOIN project_workflows pw ON pw.work_id = w.work_id
         WHERE pw.project_id = ?
         ORDER BY pw.created_at DESC, w.work_id",
    )
    .bind(&id)
    .fetch_all(pool.as_ref())
    .await?;

    let items: Vec<Value> = rows
        .into_iter()
        .filter_map(|r| {
            let graph_json: String = r.get("graph_json");
            let graph: PlanGraph = serde_json::from_str(&graph_json).ok()?;
            Some(json!({
                "planId": r.get::<String, _>("work_id"),
                "objective": graph.objective,
                "state": r.get::<String, _>("state"),
                "reason": r.get::<String, _>("reason"),
                "planVersion": r.get::<i64, _>("work_version"),
                "revisionId": r.get::<String, _>("revision_id"),
                "conversationId": r.get::<Option<String>, _>("conversation_id"),
                "createdAt": r.get::<String, _>("created_at"),
                "updatedAt": r.get::<String, _>("updated_at"),
            }))
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}

pub async fn link_project_plan(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<LinkPlanRequest>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let project_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
            .bind(&id)
            .fetch_one(pool.as_ref())
            .await?;
    if !project_exists {
        return Err(AppError::NotFound(format!("project {id} not found")));
    }

    let plan_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE work_id = ?)")
            .bind(&payload.plan_id)
            .fetch_one(pool.as_ref())
            .await?;
    if !plan_exists {
        return Err(AppError::NotFound(format!(
            "plan {} not found",
            payload.plan_id
        )));
    }

    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT OR IGNORE INTO project_workflows (project_id, work_id, created_at) VALUES (?, ?, ?)",
    )
    .bind(&id)
    .bind(&payload.plan_id)
    .bind(&now)
    .execute(pool.as_ref())
    .await?;

    Ok(Json(json!({ "ok": true })))
}

pub async fn unlink_project_plan(
    Path((id, plan_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    sqlx::query("DELETE FROM project_workflows WHERE project_id = ? AND work_id = ?")
        .bind(&id)
        .bind(&plan_id)
        .execute(pool.as_ref())
        .await?;

    Ok(Json(json!({ "ok": true })))
}
