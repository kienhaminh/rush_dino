//! `workflow_environments` and `workflow_environment_services` rows.
use std::path::PathBuf;

use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::{EnvironmentRecord, EnvironmentState, ProxyMode, ServiceRecord, ServiceState};

fn parse_state(text: &str) -> Result<EnvironmentState> {
    Ok(match text {
        "provisioning" => EnvironmentState::Provisioning,
        "ready" => EnvironmentState::Ready,
        "stopped" => EnvironmentState::Stopped,
        "failed" => EnvironmentState::Failed,
        other => {
            return Err(AppError::Agent(format!(
                "unknown environment state {other}"
            )))
        }
    })
}

fn parse_service_state(text: &str) -> Result<ServiceState> {
    Ok(match text {
        "starting" => ServiceState::Starting,
        "running" => ServiceState::Running,
        "stopped" => ServiceState::Stopped,
        "failed" => ServiceState::Failed,
        other => return Err(AppError::Agent(format!("unknown service state {other}"))),
    })
}

pub(super) async fn insert(
    pool: &SqlitePool,
    record: &EnvironmentRecord,
    folder_id: Option<&str>,
    spec_hash: &str,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO workflow_environments (id, project_id, project_slug, source_folder_id, \
         repository, worktree_path, branch, base_commit, spec_hash, proxy_mode, state, error, \
         created_at, last_active_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&record.id)
    .bind(&record.project_id)
    .bind(&record.project_slug)
    .bind(folder_id)
    .bind(record.repository.to_string_lossy())
    .bind(record.worktree.to_string_lossy())
    .bind(&record.branch)
    .bind(&record.base_commit)
    .bind(spec_hash)
    .bind(record.proxy.as_str())
    .bind(record.state.as_str())
    .bind(&record.error)
    .bind(&record.created_at)
    .bind(&record.created_at)
    .execute(&mut *tx)
    .await?;
    for (position, service) in record.services.iter().enumerate() {
        sqlx::query(
            "INSERT INTO workflow_environment_services (environment_id, name, position, \
             is_primary, port, domain_label, execution_id, state) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&record.id)
        .bind(&service.name)
        .bind(i64::try_from(position).unwrap_or(i64::MAX))
        .bind(service.primary)
        .bind(service.port.map(i64::from))
        .bind(&service.domain_label)
        .bind(&service.execution_id)
        .bind(service.state.as_str())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Saves the environment's state and every service row.
pub(super) async fn save(pool: &SqlitePool, record: &EnvironmentRecord) -> Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE workflow_environments SET state = ?, error = ?, last_active_at = ? WHERE id = ?",
    )
    .bind(record.state.as_str())
    .bind(&record.error)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(&record.id)
    .execute(&mut *tx)
    .await?;
    for service in &record.services {
        sqlx::query(
            "UPDATE workflow_environment_services SET port = ?, domain_label = ?, \
             execution_id = ?, state = ? WHERE environment_id = ? AND name = ?",
        )
        .bind(service.port.map(i64::from))
        .bind(&service.domain_label)
        .bind(&service.execution_id)
        .bind(service.state.as_str())
        .bind(&record.id)
        .bind(&service.name)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn delete(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM workflow_environments WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn load(pool: &SqlitePool, id: &str) -> Result<Option<EnvironmentRecord>> {
    let rows = select(pool, Some(id)).await?;
    Ok(rows.into_iter().next())
}

/// Every environment, newest first.
pub(super) async fn list(pool: &SqlitePool) -> Result<Vec<EnvironmentRecord>> {
    select(pool, None).await
}

async fn select(pool: &SqlitePool, id: Option<&str>) -> Result<Vec<EnvironmentRecord>> {
    let rows = sqlx::query(
        "SELECT id, project_id, project_slug, repository, worktree_path, branch, base_commit, \
         proxy_mode, state, error, created_at FROM workflow_environments \
         WHERE ? IS NULL OR id = ? ORDER BY created_at DESC, id",
    )
    .bind(id)
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.try_get("id")?;
        let services = sqlx::query(
            "SELECT name, is_primary, port, domain_label, execution_id, state \
             FROM workflow_environment_services WHERE environment_id = ? ORDER BY position",
        )
        .bind(&id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| {
            let state = parse_service_state(&row.try_get::<String, _>("state")?)?;
            Ok(ServiceRecord {
                name: row.try_get("name")?,
                primary: row.try_get("is_primary")?,
                port: row
                    .try_get::<Option<i64>, _>("port")?
                    .and_then(|port| u16::try_from(port).ok()),
                running: state == ServiceState::Running,
                state,
                domain_label: row.try_get("domain_label")?,
                execution_id: row.try_get("execution_id")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
        records.push(EnvironmentRecord {
            id,
            project_id: row.try_get("project_id")?,
            project_slug: row.try_get("project_slug")?,
            repository: PathBuf::from(row.try_get::<String, _>("repository")?),
            worktree: PathBuf::from(row.try_get::<String, _>("worktree_path")?),
            branch: row.try_get("branch")?,
            base_commit: row.try_get("base_commit")?,
            proxy: ProxyMode::parse(&row.try_get::<String, _>("proxy_mode")?)?,
            state: parse_state(&row.try_get::<String, _>("state")?)?,
            services,
            error: row.try_get("error")?,
            created_at: row.try_get("created_at")?,
        });
    }
    Ok(records)
}
