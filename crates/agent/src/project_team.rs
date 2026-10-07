use std::sync::Arc;

use rushdino_common::{starter_team::PROJECT_MANAGER, AppError, Result};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::agent_manager::AgentManager;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPm {
    pub agent_id: String,
    pub session_id: String,
    pub state: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMember {
    pub project_id: String,
    pub agent_id: String,
    pub session_id: String,
    pub role: String,
    pub manager_agent_id: Option<String>,
}

pub struct ProjectAgentRegistration<'a> {
    pub project_id: &'a str,
    pub pm: &'a ProjectPm,
    pub run_id: &'a str,
    pub actor_agent_id: &'a str,
    pub actor_session_id: &'a str,
    pub agent_id: &'a str,
}

pub struct ProjectTeam {
    pool: Arc<SqlitePool>,
    agents: Arc<AgentManager>,
    ensure_lock: Mutex<()>,
}

impl ProjectTeam {
    pub fn new(pool: Arc<SqlitePool>, agents: Arc<AgentManager>) -> Self {
        Self {
            pool,
            agents,
            ensure_lock: Mutex::new(()),
        }
    }

    pub async fn ensure_pm(&self, project_id: &str) -> Result<ProjectPm> {
        let _guard = self.ensure_lock.lock().await;
        let project_exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?)")
                .bind(project_id)
                .fetch_one(self.pool.as_ref())
                .await?;
        if !project_exists {
            return Err(AppError::NotFound(format!("unknown Project: {project_id}")));
        }

        let existing = self.pm(project_id).await?;
        let agent_id = existing
            .as_ref()
            .map(|pm| pm.agent_id.clone())
            .unwrap_or_else(|| PROJECT_MANAGER.name.to_owned());
        let session_id = existing
            .as_ref()
            .map(|pm| pm.session_id.clone())
            .unwrap_or_else(project_pm_session_id);
        if self.agents.get(&agent_id).is_none() {
            return Err(AppError::Validation(format!(
                "Project PM definition {agent_id} is missing"
            )));
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO project_pm (project_id, agent_id, session_id, state) VALUES (?, ?, ?, 'pending') \
             ON CONFLICT(project_id) DO NOTHING",
        )
        .bind(project_id)
        .bind(&agent_id)
        .bind(&session_id)
        .execute(&mut *tx)
        .await?;

        let assignment = sqlx::query(
            "SELECT agent_id, session_id, state, error FROM project_pm WHERE project_id = ?",
        )
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
        let assigned = map_pm_row(assignment);
        if self.agents.get(&assigned.agent_id).is_none() {
            return Err(AppError::Validation(format!(
                "Project PM definition {} is missing",
                assigned.agent_id
            )));
        }

        let owner = sqlx::query(
            "SELECT session_id, role, manager_agent_id FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(&assigned.agent_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(owner) = owner {
            let session_id: String = owner.get("session_id");
            let role: String = owner.get("role");
            let manager_agent_id: Option<String> = owner.get("manager_agent_id");
            if role != "pm" || manager_agent_id.is_some() {
                return Err(AppError::Conflict(format!(
                    "agent identity {} is already a Project specialist",
                    assigned.agent_id
                )));
            }
            if session_id != assigned.session_id {
                sqlx::query(
                    "UPDATE project_team_members SET session_id = ? WHERE project_id = ? AND agent_id = ?",
                )
                .bind(&assigned.session_id)
                .bind(project_id)
                .bind(&assigned.agent_id)
                .execute(&mut *tx)
                .await?;
            }
        } else {
            sqlx::query(
                "INSERT INTO project_team_members (project_id, agent_id, session_id, role, manager_agent_id) VALUES (?, ?, ?, 'pm', NULL)",
            )
            .bind(project_id)
            .bind(&assigned.agent_id)
            .bind(&assigned.session_id)
            .execute(&mut *tx)
            .await?;
        }

        if assigned.state == "failed" {
            sqlx::query(
                "UPDATE project_pm SET state = 'pending', error = NULL, updated_at = CURRENT_TIMESTAMP WHERE project_id = ?",
            )
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        self.pm(project_id).await?.ok_or_else(|| {
            AppError::Agent(format!("failed to persist Project PM for {project_id}"))
        })
    }

    /// Rechecks assignments without recreating missing Project-specific agent definitions.
    pub async fn restore_pms(&self) -> Result<()> {
        let projects: Vec<String> = sqlx::query_scalar("SELECT project_id FROM project_pm")
            .fetch_all(self.pool.as_ref())
            .await?;
        for project_id in projects {
            if let Err(error) = self.ensure_pm(&project_id).await {
                tracing::warn!(%project_id, %error, "Project PM assignment not restored");
            }
        }
        Ok(())
    }

    pub async fn pm(&self, project_id: &str) -> Result<Option<ProjectPm>> {
        let row = sqlx::query(
            "SELECT project_id, agent_id, session_id, state, error FROM project_pm WHERE project_id = ?",
        )
        .bind(project_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(map_pm_row))
    }

    pub async fn pm_for_run(
        &self,
        project_id: &str,
        agent_id: &str,
        run_id: &str,
    ) -> Result<Option<ProjectPm>> {
        let row = sqlx::query(
            "SELECT pm.project_id, pm.agent_id, pm.session_id, pm.state, pm.error \
             FROM project_pm pm JOIN runtime_run_projects rp \
               ON rp.project_id = pm.project_id AND rp.agent_id = pm.agent_id AND rp.session_id = pm.session_id \
             WHERE pm.project_id = ? AND pm.agent_id = ? AND rp.run_id = ?",
        )
        .bind(project_id)
        .bind(agent_id)
        .bind(run_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(map_pm_row))
    }

    pub async fn member_in_project(
        &self,
        project_id: &str,
        agent_id: &str,
    ) -> Result<Option<ProjectMember>> {
        let row = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id \
             FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(agent_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(member_from_row))
    }

    pub async fn owner_of(&self, agent_id: &str) -> Result<Option<ProjectMember>> {
        let rows = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id \
             FROM project_team_members WHERE agent_id = ? ORDER BY project_id LIMIT 2",
        )
        .bind(agent_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        if rows.len() > 1 {
            return Err(AppError::Validation(format!(
                "agent {agent_id} belongs to more than one Project; supply Project scope"
            )));
        }
        Ok(rows.into_iter().next().map(member_from_row))
    }

    pub async fn owners_of(&self, agent_id: &str) -> Result<Vec<ProjectMember>> {
        let rows = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id \
             FROM project_team_members WHERE agent_id = ? ORDER BY project_id",
        )
        .bind(agent_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows.into_iter().map(member_from_row).collect())
    }

    pub async fn session_for_agent(
        &self,
        project_id: &str,
        agent_id: &str,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT session_id FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(agent_id)
        .fetch_optional(self.pool.as_ref())
        .await?)
    }

    pub async fn project_of_pm(&self, agent_id: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT project_id FROM project_pm WHERE agent_id = ? ORDER BY project_id LIMIT 1",
        )
        .bind(agent_id)
        .fetch_optional(self.pool.as_ref())
        .await?)
    }

    pub async fn set_pm_state(
        &self,
        project_id: &str,
        state: &str,
        error: Option<&str>,
    ) -> Result<()> {
        if !matches!(state, "pending" | "initializing" | "ready" | "failed") {
            return Err(AppError::Validation(format!(
                "invalid Project PM state: {state}"
            )));
        }
        let result = sqlx::query(
            "UPDATE project_pm SET state = ?, error = ?, updated_at = CURRENT_TIMESTAMP WHERE project_id = ?",
        )
        .bind(state)
        .bind(error)
        .bind(project_id)
        .execute(self.pool.as_ref())
        .await?;
        if result.rows_affected() != 1 {
            return Err(AppError::NotFound(format!(
                "Project PM not found for {project_id}"
            )));
        }
        Ok(())
    }

    pub async fn members(&self, project_id: &str) -> Result<Vec<ProjectMember>> {
        let rows = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id FROM project_team_members WHERE project_id = ? ORDER BY role, agent_id",
        )
        .bind(project_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows.into_iter().map(member_from_row).collect())
    }

    pub async fn project_name(&self, project_id: &str) -> Result<String> {
        sqlx::query_scalar("SELECT name FROM projects WHERE id = ?")
            .bind(project_id)
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown Project: {project_id}")))
    }

    pub async fn register_specialist(
        &self,
        registration: ProjectAgentRegistration<'_>,
    ) -> Result<ProjectMember> {
        let ProjectAgentRegistration {
            project_id,
            pm: assigned_pm,
            run_id,
            actor_agent_id,
            actor_session_id,
            agent_id,
        } = registration;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let pm_row = sqlx::query(
            "SELECT pm.agent_id, pm.session_id, pm.state FROM project_pm pm \
             JOIN runtime_run_projects rp ON rp.project_id = pm.project_id AND rp.agent_id = pm.agent_id AND rp.session_id = pm.session_id \
             WHERE pm.project_id = ? AND rp.run_id = ?",
        )
        .bind(project_id)
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::Validation("Project agent has no active dispatch run".into()))?;
        let assigned_pm_id: String = pm_row.get("agent_id");
        let assigned_pm_session: String = pm_row.get("session_id");
        let state: String = pm_row.get("state");
        if assigned_pm_id != assigned_pm.agent_id
            || assigned_pm_session != assigned_pm.session_id
            || state != "ready"
        {
            return Err(AppError::Validation(
                "only an initialized Project PM can delegate Project work".into(),
            ));
        }

        let caller = sqlx::query(
            "SELECT session_id FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(actor_agent_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::Validation("Project agent is outside this Project".into()))?;
        let caller_session_id: String = caller.get("session_id");
        if caller_session_id != actor_session_id {
            return Err(AppError::Validation(
                "Project agent session does not match its Project assignment".into(),
            ));
        }
        if assigned_pm_id == agent_id {
            return Err(AppError::Validation(
                "a Project PM cannot delegate to itself".into(),
            ));
        }
        if self.agents.get(agent_id).is_none() {
            return Err(AppError::Validation(format!(
                "unknown global agent: {agent_id}"
            )));
        }

        if let Some(existing) = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id \
             FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(agent_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            let member = member_from_row(existing);
            if member.role != "specialist" {
                return Err(AppError::Validation(
                    "Project PM definitions receive work through project dispatch".into(),
                ));
            }
            tx.commit().await?;
            return Ok(member);
        }

        let session_id = project_agent_session_id();
        sqlx::query(
            "INSERT INTO project_team_members (project_id, agent_id, session_id, role, manager_agent_id) VALUES (?, ?, ?, 'specialist', ?)",
        )
        .bind(project_id)
        .bind(agent_id)
        .bind(session_id)
        .bind(&assigned_pm_id)
        .execute(&mut *tx)
        .await?;
        let member = sqlx::query(
            "SELECT project_id, agent_id, session_id, role, manager_agent_id \
             FROM project_team_members WHERE project_id = ? AND agent_id = ?",
        )
        .bind(project_id)
        .bind(agent_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(member_from_row(member))
    }

    pub async fn remove_specialist(&self, project_id: &str, agent_id: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM project_team_members WHERE project_id = ? AND agent_id = ? AND role = 'specialist'",
        )
        .bind(project_id)
        .bind(agent_id)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }
}

fn project_pm_session_id() -> String {
    format!("project-pm-{}", Uuid::new_v4().simple())
}

fn project_agent_session_id() -> String {
    format!("project-agent-{}", Uuid::new_v4().simple())
}

fn map_pm_row(row: sqlx::sqlite::SqliteRow) -> ProjectPm {
    ProjectPm {
        agent_id: row.get("agent_id"),
        session_id: row.get("session_id"),
        state: row.get("state"),
        error: row.get("error"),
    }
}

fn member_from_row(row: sqlx::sqlite::SqliteRow) -> ProjectMember {
    ProjectMember {
        project_id: row.get("project_id"),
        agent_id: row.get("agent_id"),
        session_id: row.get("session_id"),
        role: row.get("role"),
        manager_agent_id: row.get("manager_agent_id"),
    }
}
