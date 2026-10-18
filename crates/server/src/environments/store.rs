//! `workflow_environments` and `workflow_environment_services` rows.
use std::path::PathBuf;

use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

use super::{EnvironmentRecord, EnvironmentState, Owner, ProxyMode, ServiceRecord, ServiceState};

fn parse_state(text: &str) -> Result<EnvironmentState> {
    Ok(match text {
        "provisioning" => EnvironmentState::Provisioning,
        "ready" => EnvironmentState::Ready,
        "stopped" => EnvironmentState::Stopped,
        "failed" => EnvironmentState::Failed,
        "handed_off" => EnvironmentState::HandedOff,
        "discarded" => EnvironmentState::Discarded,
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
        "INSERT INTO workflow_environments (id, task_id, phase_id, workflow_id, node_id, \
         project_id, project_slug, source_folder_id, repository, worktree_path, branch, \
         base_commit, base_ref, spec_hash, proxy_mode, state, error, data_strategy, data_ref, \
         created_at, last_active_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&record.id)
    .bind(&record.owner.task_id)
    .bind(&record.owner.phase_id)
    .bind(&record.owner.workflow_id)
    .bind(&record.owner.node_id)
    .bind(&record.project_id)
    .bind(&record.project_slug)
    .bind(folder_id)
    .bind(record.repository.to_string_lossy())
    .bind(record.worktree.to_string_lossy())
    .bind(&record.branch)
    .bind(&record.base_commit)
    .bind(&record.base_ref)
    .bind(spec_hash)
    .bind(record.proxy.as_str())
    .bind(record.state.as_str())
    .bind(&record.error)
    .bind(&record.data_strategy)
    .bind(&record.data_ref)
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
        "UPDATE workflow_environments SET state = ?, error = ?, candidate_commit = ?, \
         data_ref = ?, pr_url = ?, expires_at = ?, last_active_at = ? WHERE id = ?",
    )
    .bind(record.state.as_str())
    .bind(&record.error)
    .bind(&record.candidate_commit)
    .bind(&record.data_ref)
    .bind(&record.pr_url)
    .bind(&record.expires_at)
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

/// Frees a final environment's `(workflow_id, node_id)` so a retried node can create another.
pub(super) async fn detach_node(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE workflow_environments SET node_id = NULL WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn load(pool: &SqlitePool, id: &str) -> Result<Option<EnvironmentRecord>> {
    let rows = select(pool, Some(id), None, None).await?;
    Ok(rows.into_iter().next())
}

/// The environment a Workflow node created, if any.
pub(super) async fn by_node(
    pool: &SqlitePool,
    workflow_id: &str,
    node_id: &str,
) -> Result<Option<EnvironmentRecord>> {
    let rows = select(pool, None, Some((workflow_id, node_id)), None).await?;
    Ok(rows.into_iter().next())
}

/// Environments whose `expires_at` has passed.
pub(super) async fn expired(pool: &SqlitePool, now: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM workflow_environments WHERE expires_at IS NOT NULL AND expires_at <= ? \
         ORDER BY expires_at",
    )
    .bind(now)
    .fetch_all(pool)
    .await?)
}

/// Every environment, newest first.
pub(super) async fn list(pool: &SqlitePool) -> Result<Vec<EnvironmentRecord>> {
    select(pool, None, None, None).await
}

pub(super) async fn for_task(pool: &SqlitePool, task_id: &str) -> Result<Vec<EnvironmentRecord>> {
    select(pool, None, None, Some(task_id)).await
}

async fn select(
    pool: &SqlitePool,
    id: Option<&str>,
    node: Option<(&str, &str)>,
    task_id: Option<&str>,
) -> Result<Vec<EnvironmentRecord>> {
    let (workflow_id, node_id) = node.unzip();
    let rows = sqlx::query(
        "SELECT id, task_id, phase_id, workflow_id, node_id, project_id, project_slug, \
         repository, worktree_path, branch, base_commit, base_ref, candidate_commit, proxy_mode, \
         state, error, data_strategy, data_ref, pr_url, created_at, expires_at \
         FROM workflow_environments \
         WHERE (? IS NULL OR id = ?) AND (? IS NULL OR (workflow_id = ? AND node_id = ?)) \
         AND (? IS NULL OR task_id = ?) \
         ORDER BY created_at DESC, id",
    )
    .bind(id)
    .bind(id)
    .bind(workflow_id)
    .bind(workflow_id)
    .bind(node_id)
    .bind(task_id)
    .bind(task_id)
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
            base_ref: row.try_get("base_ref")?,
            candidate_commit: row.try_get("candidate_commit")?,
            owner: Owner {
                task_id: row.try_get("task_id")?,
                phase_id: row.try_get("phase_id")?,
                workflow_id: row.try_get("workflow_id")?,
                node_id: row.try_get("node_id")?,
            },
            proxy: ProxyMode::parse(&row.try_get::<String, _>("proxy_mode")?)?,
            state: parse_state(&row.try_get::<String, _>("state")?)?,
            services,
            error: row.try_get("error")?,
            data_strategy: row.try_get("data_strategy")?,
            data_ref: row.try_get("data_ref")?,
            pr_url: row.try_get("pr_url")?,
            created_at: row.try_get("created_at")?,
            expires_at: row.try_get("expires_at")?,
        });
    }
    Ok(records)
}
