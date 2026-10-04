use std::sync::Arc;

use rushdino_common::{
    starter_team::{write_avatar, PROJECT_MANAGER},
    AppError, Result,
};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use tokio::sync::Mutex;

use crate::agent_manager::{AgentManager, AgentTemplate};

pub const PROJECT_PM_TOOLS: &str = "library_search, knowledge_graph, spec, plan, command, delegate, read, write, edit, glob, grep, agent_inbox, request_user_input, spawn_agents, agent_team";

const PROJECT_PM_SYSTEM_PROMPT: &str = "You are the project manager for this Project. Start by orienting yourself with the Project Library and Specs, then use Plans to organize work that needs multiple steps. Delegate focused work to Project specialists when it helps. You may create, update, and resume specialists assigned to this Project. Keep their role, Project, and manager assignment explicit. Do not manage Main's global team or another Project's team.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPm {
    pub agent_id: String,
    pub state: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMember {
    pub project_id: String,
    pub agent_id: String,
    pub role: String,
    pub manager_agent_id: Option<String>,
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
        let project = sqlx::query("SELECT name, description FROM projects WHERE id = ?")
            .bind(project_id)
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown Project: {project_id}")))?;
        let project_name: String = project.get("name");
        let project_description: String = project.get("description");
        let agent_id = pm_agent_id(project_id)?;

        let existing_pm =
            sqlx::query("SELECT agent_id, state, error FROM project_pm WHERE project_id = ?")
                .bind(project_id)
                .fetch_optional(self.pool.as_ref())
                .await?;

        if let Some(row) = &existing_pm {
            let current_id: String = row.get("agent_id");
            if current_id != agent_id {
                return Err(AppError::Conflict(format!(
                    "Project {project_id} is already assigned to PM {current_id}"
                )));
            }
        } else if self.agents.get(&agent_id).is_some() {
            return Err(AppError::Conflict(format!(
                "agent identity {agent_id} is already in use"
            )));
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let project_exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
                .bind(project_id)
                .fetch_optional(&mut *tx)
                .await?;
        if project_exists.is_none() {
            return Err(AppError::NotFound(format!("unknown Project: {project_id}")));
        }
        sqlx::query(
            "INSERT INTO project_pm (project_id, agent_id, state) VALUES (?, ?, 'initializing') \
             ON CONFLICT(project_id) DO NOTHING",
        )
        .bind(project_id)
        .bind(&agent_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|error| error.is_unique_violation())
            {
                AppError::Conflict(format!("PM identity {agent_id} is already assigned"))
            } else {
                error.into()
            }
        })?;

        let assignment = sqlx::query("SELECT agent_id, state FROM project_pm WHERE project_id = ?")
            .bind(project_id)
            .fetch_one(&mut *tx)
            .await?;
        let assigned_id: String = assignment.get("agent_id");
        if assigned_id != agent_id {
            return Err(AppError::Conflict(format!(
                "Project {project_id} is already assigned to PM {assigned_id}"
            )));
        }

        if assignment.get::<String, _>("state") == "failed" {
            sqlx::query(
                "UPDATE project_pm SET state = 'initializing', error = NULL, updated_at = CURRENT_TIMESTAMP WHERE project_id = ?",
            )
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        }

        let owner = sqlx::query(
            "SELECT project_id, role, manager_agent_id FROM project_team_members WHERE agent_id = ?",
        )
        .bind(&agent_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(owner) = owner {
            let owner_project: String = owner.get("project_id");
            let role: String = owner.get("role");
            let manager_agent_id: Option<String> = owner.get("manager_agent_id");
            if owner_project != project_id || role != "pm" || manager_agent_id.is_some() {
                return Err(AppError::Conflict(format!(
                    "agent identity {agent_id} is owned by another team"
                )));
            }
        } else {
            sqlx::query(
                "INSERT INTO project_team_members (agent_id, project_id, role, manager_agent_id) VALUES (?, ?, 'pm', NULL)",
            )
            .bind(&agent_id)
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        if let Some(template) = self.agents.get(&agent_id) {
            if template.name != agent_id {
                return Err(AppError::Conflict(format!(
                    "agent identity {agent_id} resolves to template {}",
                    template.name
                )));
            }
        } else if let Err(error) = self.agents.save(&pm_template(
            &agent_id,
            &project_name,
            &project_description,
            project_id,
        )) {
            let details = error.to_string();
            let _ = self
                .set_pm_state(project_id, "failed", Some(&details))
                .await;
            return Err(error);
        }

        write_avatar(self.agents.agents_dir(), &agent_id, &PROJECT_MANAGER)?;

        self.pm(project_id).await?.ok_or_else(|| {
            AppError::Agent(format!("failed to persist Project PM for {project_id}"))
        })
    }

    /// Re-ensures the PM of every Project that has one, so a PM whose definition or avatar
    /// went missing gets them back.
    pub async fn restore_pms(&self) -> Result<()> {
        let projects: Vec<String> = sqlx::query_scalar("SELECT project_id FROM project_pm")
            .fetch_all(self.pool.as_ref())
            .await?;
        for project_id in projects {
            if let Err(error) = self.ensure_pm(&project_id).await {
                tracing::warn!(%project_id, %error, "Project PM not restored");
            }
        }
        Ok(())
    }

    pub async fn pm(&self, project_id: &str) -> Result<Option<ProjectPm>> {
        let row = sqlx::query("SELECT agent_id, state, error FROM project_pm WHERE project_id = ?")
            .bind(project_id)
            .fetch_optional(self.pool.as_ref())
            .await?;
        Ok(row.map(|row| ProjectPm {
            agent_id: row.get("agent_id"),
            state: row.get("state"),
            error: row.get("error"),
        }))
    }

    pub async fn owner_of(&self, agent_id: &str) -> Result<Option<ProjectMember>> {
        let row = sqlx::query(
            "SELECT project_id, agent_id, role, manager_agent_id FROM project_team_members WHERE agent_id = ?",
        )
        .bind(agent_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        Ok(row.map(member_from_row))
    }

    pub async fn project_of_pm(&self, agent_id: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT project_id FROM project_pm WHERE agent_id = ?")
                .bind(agent_id)
                .fetch_optional(self.pool.as_ref())
                .await?,
        )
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
            "SELECT project_id, agent_id, role, manager_agent_id FROM project_team_members WHERE project_id = ? ORDER BY role, agent_id",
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
        project_id: &str,
        manager_agent_id: &str,
        agent_id: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let pm = sqlx::query("SELECT agent_id, state FROM project_pm WHERE project_id = ?")
            .bind(project_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::Validation("Project has no PM".into()))?;
        let assigned_id: String = pm.get("agent_id");
        let state: String = pm.get("state");
        if assigned_id != manager_agent_id || state != "ready" {
            return Err(AppError::Validation(
                "only a ready Project PM can create specialists".into(),
            ));
        }
        let existing = sqlx::query(
            "SELECT project_id, role, manager_agent_id FROM project_team_members WHERE agent_id = ?",
        )
        .bind(agent_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(existing) = existing {
            let owner = member_from_owner_row(agent_id, existing);
            if owner.project_id == project_id
                && owner.role == "specialist"
                && owner.manager_agent_id.as_deref() == Some(manager_agent_id)
            {
                return Err(AppError::Conflict(format!(
                    "specialist identity {agent_id} is already assigned"
                )));
            }
            return Err(AppError::Conflict(format!(
                "agent identity {agent_id} is owned by another team"
            )));
        }
        sqlx::query(
            "INSERT INTO project_team_members (agent_id, project_id, role, manager_agent_id) VALUES (?, ?, 'specialist', ?)",
        )
        .bind(agent_id)
        .bind(project_id)
        .bind(manager_agent_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn remove_specialist(&self, agent_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM project_team_members WHERE agent_id = ? AND role = 'specialist'")
            .bind(agent_id)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}

pub fn pm_agent_id(project_id: &str) -> Result<String> {
    let suffix = project_id
        .rsplit_once('_')
        .map(|(_, suffix)| suffix)
        .unwrap_or(project_id);
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(AppError::Validation(format!(
            "Project id cannot form a safe PM identity: {project_id}"
        )));
    }
    Ok(format!("pm-{}", suffix.to_ascii_lowercase()))
}

pub fn pm_template(
    agent_id: &str,
    project_name: &str,
    project_description: &str,
    project_id: &str,
) -> AgentTemplate {
    let project_name = project_name.replace(['\n', '\r'], " ");
    let project_detail = if project_description.trim().is_empty() {
        String::new()
    } else {
        format!("\nProject description: {}", project_description.trim())
    };
    AgentTemplate {
        name: agent_id.to_owned(),
        description: format!("Project manager for {}", project_name.trim()),
        system_prompt: format!(
            "{}\n\n{PROJECT_PM_SYSTEM_PROMPT}\n\nProject: {project_name} ({project_id}){project_detail}",
            PROJECT_MANAGER.system_prompt
        ),
        icon: Some("🦖".to_owned()),
        tools: Some(PROJECT_PM_TOOLS.to_owned()),
        skills: None,
        color: None,
        model: None,
        inbox_enabled: true,
        claim_tags: Some(format!("project:{project_id}, manager")),
        temperament: Some(PROJECT_MANAGER.temperament.to_owned()),
        model_tier: None,
        sandbox_policy: None,
    }
}

fn member_from_row(row: sqlx::sqlite::SqliteRow) -> ProjectMember {
    ProjectMember {
        project_id: row.get("project_id"),
        agent_id: row.get("agent_id"),
        role: row.get("role"),
        manager_agent_id: row.get("manager_agent_id"),
    }
}

fn member_from_owner_row(agent_id: &str, row: sqlx::sqlite::SqliteRow) -> ProjectMember {
    ProjectMember {
        project_id: row.get("project_id"),
        agent_id: agent_id.to_owned(),
        role: row.get("role"),
        manager_agent_id: row.get("manager_agent_id"),
    }
}
