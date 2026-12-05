use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use super::{
    checked_status,
    now_iso, parse_metrics, parse_series,
    projects::{load_project, touch_project},
    short_label,
};

const RUN_STATUSES: &[&str] = &["queued", "running", "done", "failed", "oom", "cancelled"];
const MAX_METRICS: usize = 16;
const MAX_SERIES: usize = 2000;

const RUN_COLUMNS: &str = "r.id, r.experiment_id, r.label, r.backend, r.status, r.sessions_done, \
    r.sessions_total, r.metrics, r.series, r.created_at, r.updated_at, r.finished_at";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchRun {
    pub id: String,
    pub experiment_id: String,
    pub label: String,
    pub backend: String,
    pub status: String,
    pub sessions_done: i64,
    pub sessions_total: Option<i64>,
    pub metrics: BTreeMap<String, f64>,
    pub series: Vec<f64>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchPaper {
    pub id: String,
    pub project_id: String,
    pub experiment_id: Option<String>,
    pub title: String,
    pub source: String,
    pub url: Option<String>,
    pub quote: String,
    pub created_at: String,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunInput {
    pub label: Option<String>,
    pub backend: Option<String>,
    pub status: Option<String>,
    pub sessions_done: Option<i64>,
    pub sessions_total: Option<i64>,
    /// Merged into the run's metrics; a name mapped to `null` is removed.
    pub metrics: Option<BTreeMap<String, Option<f64>>>,
    /// Replaces the run's primary-metric series.
    pub series: Option<Vec<f64>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatePaperRequest {
    pub title: String,
    pub source: Option<String>,
    pub url: Option<String>,
    pub quote: Option<String>,
    pub experiment_id: Option<String>,
}

pub(crate) struct RunFields {
    pub(crate) backend: String,
    pub(crate) status: String,
    pub(crate) sessions_done: i64,
    pub(crate) sessions_total: Option<i64>,
    pub(crate) metrics: BTreeMap<String, f64>,
    pub(crate) series: Vec<f64>,
}

fn map_run(row: sqlx::sqlite::SqliteRow) -> Result<ResearchRun> {
    let metrics_raw: String = row.try_get("metrics")?;
    let series_raw: String = row.try_get("series")?;
    Ok(ResearchRun {
        id: row.try_get("id")?,
        experiment_id: row.try_get("experiment_id")?,
        label: row.try_get("label")?,
        backend: row.try_get("backend")?,
        status: row.try_get("status")?,
        sessions_done: row.try_get("sessions_done")?,
        sessions_total: row.try_get("sessions_total")?,
        metrics: parse_metrics(&metrics_raw),
        series: parse_series(&series_raw),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

async fn load_run(pool: &sqlx::SqlitePool, id: &str) -> Result<ResearchRun> {
    let row = sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM research_runs r WHERE r.id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown research run: {id}")))?;
    map_run(row)
}

pub(crate) async fn list_runs(
    pool: &sqlx::SqlitePool,
    project_id: Option<&str>,
    experiment_id: Option<&str>,
) -> Result<Vec<ResearchRun>> {
    let rows = sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM research_runs r \
         JOIN research_experiments e ON e.id = r.experiment_id \
         WHERE (?1 IS NULL OR e.project_id = ?1) AND (?2 IS NULL OR r.experiment_id = ?2) \
         ORDER BY r.created_at DESC, r.rowid DESC LIMIT 200"
    ))
    .bind(project_id)
    .bind(experiment_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(map_run).collect()
}

pub(crate) async fn list_papers(
    pool: &sqlx::SqlitePool,
    project_id: Option<&str>,
    experiment_id: Option<&str>,
) -> Result<Vec<ResearchPaper>> {
    let rows = sqlx::query(
        "SELECT id, project_id, experiment_id, title, source, url, quote, created_at \
         FROM research_papers WHERE (?1 IS NULL OR project_id = ?1) \
         AND (?2 IS NULL OR experiment_id = ?2) ORDER BY created_at DESC, rowid DESC LIMIT 200",
    )
    .bind(project_id)
    .bind(experiment_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ResearchPaper {
                id: row.try_get("id")?,
                project_id: row.try_get("project_id")?,
                experiment_id: row.try_get("experiment_id")?,
                title: row.try_get("title")?,
                source: row.try_get("source")?,
                url: row.try_get("url")?,
                quote: row.try_get("quote")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect::<std::result::Result<Vec<_>, sqlx::Error>>()
        .map_err(Into::into)
}

pub(crate) fn apply_run_input(mut fields: RunFields, input: RunInput) -> Result<RunFields> {
    if let Some(backend) = input.backend.as_deref() {
        fields.backend = short_label(backend, "backend", 40)?.to_ascii_lowercase();
    }
    if let Some(status) = input.status.as_deref() {
        fields.status = checked_status(status, RUN_STATUSES, "run")?;
    }
    if let Some(done) = input.sessions_done {
        if done < 0 {
            return Err(AppError::Validation(
                "sessions done cannot be negative".into(),
            ));
        }
        fields.sessions_done = done;
    }
    if let Some(total) = input.sessions_total {
        if total < 1 {
            return Err(AppError::Validation(
                "sessions total must be at least 1".into(),
            ));
        }
        fields.sessions_total = Some(total);
    }
    for (name, value) in input.metrics.unwrap_or_default() {
        let name = short_label(&name, "metric name", 40)?;
        match value {
            Some(value) if value.is_finite() => {
                fields.metrics.insert(name, value);
            }
            Some(_) => {
                return Err(AppError::Validation(format!(
                    "metric `{name}` must be a finite number"
                )))
            }
            None => {
                fields.metrics.remove(&name);
            }
        }
    }
    if fields.metrics.len() > MAX_METRICS {
        return Err(AppError::Validation(format!(
            "a run keeps at most {MAX_METRICS} metrics"
        )));
    }
    if let Some(series) = input.series {
        if series.len() > MAX_SERIES || series.iter().any(|v| !v.is_finite()) {
            return Err(AppError::Validation(format!(
                "series must be at most {MAX_SERIES} finite numbers"
            )));
        }
        fields.series = series;
    }
    Ok(fields)
}

fn is_finished(status: &str) -> bool {
    !matches!(status, "queued" | "running")
}

pub async fn create_run_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    payload: RunInput,
) -> Result<ResearchRun> {
    let project_id = super::load_experiment_project_id(pool, id).await?;
    let label = match payload.label.as_deref() {
        Some(label) => short_label(label, "run label", 40)?,
        None => {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM research_runs r JOIN research_experiments e \
                 ON e.id = r.experiment_id WHERE e.project_id = ?1",
            )
            .bind(&project_id)
            .fetch_one(pool)
            .await?;
            format!("r-{:04}", count + 1)
        }
    };
    let fields = apply_run_input(
        RunFields {
            backend: "local".into(),
            status: "running".into(),
            sessions_done: 0,
            sessions_total: None,
            metrics: BTreeMap::new(),
            series: Vec::new(),
        },
        payload,
    )?;
    let run_id = Uuid::new_v4().to_string();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO research_runs (id, experiment_id, label, backend, status, sessions_done, \
         sessions_total, metrics, series, created_at, updated_at, finished_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11)",
    )
    .bind(&run_id)
    .bind(id)
    .bind(label)
    .bind(&fields.backend)
    .bind(&fields.status)
    .bind(fields.sessions_done)
    .bind(fields.sessions_total)
    .bind(serde_json::to_string(&fields.metrics).unwrap_or_else(|_| "{}".into()))
    .bind(serde_json::to_string(&fields.series).unwrap_or_else(|_| "[]".into()))
    .bind(&now)
    .bind(is_finished(&fields.status).then_some(&now))
    .execute(pool)
    .await?;
    touch_project(pool, &project_id).await?;
    load_run(pool, &run_id).await
}

pub async fn update_run_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    payload: RunInput,
) -> Result<ResearchRun> {
    let current = load_run(pool, id).await?;
    let label = match payload.label.as_deref() {
        Some(label) => short_label(label, "run label", 40)?,
        None => current.label.clone(),
    };
    let fields = apply_run_input(
        RunFields {
            backend: current.backend,
            status: current.status.clone(),
            sessions_done: current.sessions_done,
            sessions_total: current.sessions_total,
            metrics: current.metrics,
            series: current.series,
        },
        payload,
    )?;
    let now = now_iso();
    let finished_at = if is_finished(&fields.status) {
        current.finished_at.or(Some(now.clone()))
    } else {
        None
    };
    sqlx::query(
        "UPDATE research_runs SET label = ?1, backend = ?2, status = ?3, sessions_done = ?4, \
         sessions_total = ?5, metrics = ?6, series = ?7, updated_at = ?8, finished_at = ?9 \
         WHERE id = ?10",
    )
    .bind(label)
    .bind(&fields.backend)
    .bind(&fields.status)
    .bind(fields.sessions_done)
    .bind(fields.sessions_total)
    .bind(serde_json::to_string(&fields.metrics).unwrap_or_else(|_| "{}".into()))
    .bind(serde_json::to_string(&fields.series).unwrap_or_else(|_| "[]".into()))
    .bind(&now)
    .bind(finished_at)
    .bind(id)
    .execute(pool)
    .await?;
    load_run(pool, id).await
}

pub async fn create_paper_row(
    pool: &sqlx::SqlitePool,
    project_id: &str,
    payload: CreatePaperRequest,
) -> Result<ResearchPaper> {
    let project = load_project(pool, project_id).await?;
    let title = short_label(&payload.title, "paper title", 300)?;
    let source = match payload
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(source) => short_label(source, "paper source", 120)?,
        None => String::new(),
    };
    let url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(url) => {
            let lower = url.to_ascii_lowercase();
            if !(lower.starts_with("https://") || lower.starts_with("http://"))
                || url.len() > 2000
                || url.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(AppError::Validation(
                    "paper url must be an http:// or https:// link".into(),
                ));
            }
            Some(url.to_owned())
        }
        None => None,
    };
    let quote = payload.quote.as_deref().map(str::trim).unwrap_or("");
    if quote.chars().count() > 2000 {
        return Err(AppError::Validation(
            "paper quote must be at most 2000 characters".into(),
        ));
    }
    let experiment_id = match payload
        .experiment_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(experiment_id) => {
            let exp_project_id = super::load_experiment_project_id(pool, experiment_id).await?;
            if exp_project_id != project.id {
                return Err(AppError::Validation(
                    "the experiment belongs to another project".into(),
                ));
            }
            Some(experiment_id.to_owned())
        }
        None => None,
    };
    let id = Uuid::new_v4().to_string();
    let created_at = now_iso();
    sqlx::query(
        "INSERT INTO research_papers (id, project_id, experiment_id, title, source, url, quote, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&id)
    .bind(&project.id)
    .bind(&experiment_id)
    .bind(&title)
    .bind(&source)
    .bind(&url)
    .bind(quote)
    .bind(&created_at)
    .execute(pool)
    .await?;
    touch_project(pool, &project.id).await?;
    Ok(ResearchPaper {
        id,
        project_id: project.id,
        experiment_id,
        title,
        source,
        url,
        quote: quote.to_owned(),
        created_at,
    })
}

pub(crate) async fn delete_paper_row(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    let res = sqlx::query("DELETE FROM research_papers WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown research paper: {id}")));
    }
    Ok(())
}
