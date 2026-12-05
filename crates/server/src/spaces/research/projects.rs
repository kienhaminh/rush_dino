use serde::Serialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{
    experiments::list_experiment_rows_from,
    now_iso,
    runs_papers::{list_papers, list_runs},
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchProject {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub primary_metric: String,
    pub experiment_count: i64,
    pub live_run_count: i64,
    pub paper_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn load_projects(
    pool: &sqlx::SqlitePool,
    id: Option<&str>,
) -> Result<Vec<ResearchProject>> {
    let rows = sqlx::query(
        "SELECT p.id, p.name, p.path, p.default_branch, p.primary_metric, p.created_at, p.updated_at, \
         (SELECT COUNT(*) FROM research_experiments e WHERE e.project_id = p.id) AS experiment_count, \
         (SELECT COUNT(*) FROM research_runs r JOIN research_experiments e ON e.id = r.experiment_id \
          WHERE e.project_id = p.id AND r.status IN ('queued', 'running')) AS live_run_count, \
         (SELECT COUNT(*) FROM research_papers pp WHERE pp.project_id = p.id) AS paper_count \
         FROM research_projects p WHERE (?1 IS NULL OR p.id = ?1) \
         ORDER BY p.updated_at DESC, p.id ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ResearchProject {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                path: row.try_get("path")?,
                default_branch: row.try_get("default_branch")?,
                primary_metric: row.try_get("primary_metric")?,
                experiment_count: row.try_get("experiment_count")?,
                live_run_count: row.try_get("live_run_count")?,
                paper_count: row.try_get("paper_count")?,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
            })
        })
        .collect::<std::result::Result<Vec<_>, sqlx::Error>>()
        .map_err(Into::into)
}

pub(crate) async fn load_project(pool: &sqlx::SqlitePool, id: &str) -> Result<ResearchProject> {
    load_projects(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown research project: {id}")))
}

pub(crate) async fn touch_project(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE research_projects SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_project_detail(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    let project = load_project(pool, id).await?;
    let experiments = list_experiment_rows_from(pool, runtime, Some(id), None).await?;
    let runs = list_runs(pool, Some(id), None).await?;
    let papers = list_papers(pool, Some(id), None).await?;
    Ok(json!({
        "project": project,
        "experiments": experiments,
        "runs": runs,
        "papers": papers,
    }))
}

pub(crate) async fn create_project_row(
    pool: &sqlx::SqlitePool,
    name: &str,
    path: &str,
    branch: &str,
    primary_metric: &str,
) -> Result<ResearchProject> {
    let now = now_iso();
    let id: String = sqlx::query_scalar(
        "INSERT INTO research_projects (id, name, path, default_branch, primary_metric, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, updated_at = excluded.updated_at \
         RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(name)
    .bind(path)
    .bind(branch)
    .bind(primary_metric)
    .bind(now)
    .fetch_one(pool)
    .await?;
    load_project(pool, &id).await
}

pub(crate) async fn update_project_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    name: &str,
    metric: &str,
) -> Result<ResearchProject> {
    sqlx::query(
        "UPDATE research_projects SET name = ?1, primary_metric = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(name)
    .bind(metric)
    .bind(now_iso())
    .bind(id)
    .execute(pool)
    .await?;
    load_project(pool, id).await
}

pub(crate) async fn delete_project_row(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<()> {
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM research_experiments WHERE project_id = ?1")
            .bind(id)
            .fetch_all(pool)
            .await?;
    for mission in missions {
        crate::spaces::shared::mission_lifecycle::retire_mission(
            pool,
            background_processes,
            &mission,
        )
        .await?;
    }
    let res = sqlx::query("DELETE FROM research_projects WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!(
            "unknown research project: {id}"
        )));
    }
    Ok(())
}
