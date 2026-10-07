use std::sync::Arc;

use chrono::Utc;
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{
    conversation::ConversationManager,
    project_team::ProjectTeam,
    runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata, RunSnapshot},
};

#[derive(Clone, Debug)]
pub struct ProjectRun {
    pub run_id: String,
    pub project_id: String,
    pub agent_id: String,
    pub session_id: String,
    pub origin_conversation_id: String,
    pub root_run_id: Option<String>,
}

pub struct ProjectRequests {
    pub pool: Arc<SqlitePool>,
    pub team: Arc<ProjectTeam>,
    pub runtime: Arc<AgentRuntime>,
    pub conversation: Arc<ConversationManager>,
    pub notify: Arc<tokio::sync::Notify>,
    pub broadcast: tokio::sync::broadcast::Sender<Value>,
    pub provider: String,
    pub model: String,
    pub agents: Arc<crate::agent_manager::AgentManager>,
    pub safety: Arc<crate::safety::Safety>,
}

struct PreparedProjectRequest {
    project_name: String,
    agent_id: String,
    session_id: String,
    title: String,
}

struct BackgroundConversationCleanup {
    pool: Arc<SqlitePool>,
    conversation_id: String,
    project_id: String,
    armed: bool,
}

impl BackgroundConversationCleanup {
    fn new(pool: Arc<SqlitePool>, conversation_id: String, project_id: String) -> Self {
        Self {
            pool,
            conversation_id,
            project_id,
            armed: true,
        }
    }

    async fn cleanup(&mut self) {
        if let Err(error) = remove_empty_background_conversation(
            &self.pool,
            &self.conversation_id,
            &self.project_id,
        )
        .await
        {
            tracing::warn!(conversation_id = %self.conversation_id, %error, "failed to clean up an unadmitted background conversation");
        } else {
            self.armed = false;
        }
    }
}

impl Drop for BackgroundConversationCleanup {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let pool = self.pool.clone();
        let conversation_id = self.conversation_id.clone();
        let project_id = self.project_id.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(error) = remove_empty_background_conversation(
                    &pool,
                    &conversation_id,
                    &project_id,
                )
                .await
                {
                    tracing::warn!(%conversation_id, %error, "failed to clean up a cancelled background conversation admission");
                }
            });
        }
    }
}

async fn remove_empty_background_conversation(
    pool: &SqlitePool,
    conversation_id: &str,
    project_id: &str,
) -> Result<()> {
    sqlx::query(
        "DELETE FROM conversations WHERE id=? AND owner_id='local' AND kind='user' AND source='background' \
         AND (project_id IS NULL OR project_id=?) \
         AND NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id=?) \
         AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE session_id=? OR conversation_id=?)",
    )
    .bind(conversation_id)
    .bind(project_id)
    .bind(conversation_id)
    .bind(conversation_id)
    .bind(conversation_id)
    .execute(pool)
    .await?;
    Ok(())
}

impl ProjectRequests {
    pub async fn enqueue(
        &self,
        project: &str,
        origin: &str,
        session: &str,
        task: &str,
        root_run: Option<&str>,
        save_user_message: bool,
    ) -> Result<RunSnapshot> {
        validate_nonempty_request(project, task)?;
        let conversation = self
            .conversation
            .get_owned_conversation("local", origin)
            .await
            .map_err(|error| match error {
                AppError::NotFound(_) => AppError::Validation(
                    "Project requests require Main or a matching background conversation".into(),
                ),
                error => error,
            })?;
        let is_main = origin == DESKTOP_CONVERSATION_ID
            && conversation.source == "desktop"
            && conversation.project_id.is_none();
        let is_background = conversation.source == "background"
            && conversation.project_id.as_deref() == Some(project)
            && session == origin;
        if !is_main && !is_background {
            return Err(AppError::Validation(
                "Project requests require Main or a matching background conversation".into(),
            ));
        }
        let prepared = self.prepare_request(project, task).await?;
        self.enqueue_prepared(
            project,
            origin,
            session,
            task,
            root_run,
            save_user_message,
            &conversation.source,
            prepared,
        )
        .await
    }

    pub async fn enqueue_background(
        &self,
        project: &str,
        task: &str,
        title: Option<&str>,
    ) -> Result<RunSnapshot> {
        validate_nonempty_request(project, task)?;
        let mut prepared = self.prepare_request(project, task).await?;
        let title = title
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| crate::engine_bootstrap::title_from(task).to_owned());
        prepared.title = title.clone();
        let conversation = self
            .conversation
            .create_owned_conversation("local", "background", &title)
            .await?;
        let mut cleanup = BackgroundConversationCleanup::new(
            self.pool.clone(),
            conversation.id.clone(),
            project.to_owned(),
        );
        let result = async {
            let bound = sqlx::query(
                "UPDATE conversations SET project_id=? WHERE id=? AND owner_id='local' AND kind='user' AND source='background' AND project_id IS NULL",
            )
            .bind(project)
            .bind(&conversation.id)
            .execute(self.pool.as_ref())
            .await?;
            if bound.rows_affected() != 1 {
                return Err(AppError::Conflict(
                    "Could not bind background conversation to Project".into(),
                ));
            }
            self.enqueue_prepared(
                project,
                &conversation.id,
                &conversation.id,
                task,
                None,
                true,
                &conversation.source,
                prepared,
            )
            .await
        }
        .await;
        if result.is_err() {
            cleanup.cleanup().await;
        } else {
            cleanup.armed = false;
        }
        result
    }

    async fn prepare_request(&self, project: &str, task: &str) -> Result<PreparedProjectRequest> {
        let pm = self.team.ensure_pm(project).await?;
        let project_name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
            .bind(project)
            .fetch_one(self.pool.as_ref())
            .await?;
        let project_link = format!("rushdino://projects/{project}");
        let task_title = task
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.contains(&project_link))
            .unwrap_or(task);
        let title = crate::engine_bootstrap::title_from(task_title).to_owned();
        if self.safety.kill_switch.engaged()
            || self
                .safety
                .auto_pause
                .is_paused(crate::safety::ItemKind::Agent, &pm.agent_id)
                .await?
        {
            return Err(AppError::Validation(
                "Project PM is paused; resume it before sending work".into(),
            ));
        }
        if !self
            .agents
            .get(&pm.agent_id)
            .is_some_and(|agent| agent.inbox_enabled)
        {
            return Err(AppError::Validation(
                "Project PM inbox is disabled; enable it before sending work".into(),
            ));
        }
        Ok(PreparedProjectRequest {
            project_name,
            agent_id: pm.agent_id,
            session_id: pm.session_id,
            title,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn enqueue_prepared(
        &self,
        project: &str,
        origin: &str,
        session: &str,
        task: &str,
        root_run: Option<&str>,
        save_user_message: bool,
        origin_source: &str,
        prepared: PreparedProjectRequest,
    ) -> Result<RunSnapshot> {
        self.conversation
            .create_agent_conversation_with_id(
                &prepared.session_id,
                &format!("{}: Project PM", prepared.agent_id),
            )
            .await?;
        let id = Uuid::new_v4().to_string();
        let message = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if save_user_message {
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'user',?,?)")
                .bind(format!("project-user-{id}")).bind(origin).bind(task).bind(&now).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&now)
                .bind(origin)
                .execute(&mut *tx)
                .await?;
            let name = prepared
                .project_name
                .replace('\\', "\\\\")
                .replace('[', "\\[")
                .replace(']', "\\]")
                .replace('\n', " ");
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)")
                .bind(format!("project-ack-{id}")).bind(origin).bind(format!("The Project PM is handling this request. [{name}](rushdino://projects/{project})")).bind(&now).execute(&mut *tx).await?;
        }
        AgentRuntime::insert_assistant_run_in(
            &mut tx,
            &id,
            AssistantRunParams {
                session_id: session,
                conversation_id: &prepared.session_id,
                title: &prepared.title,
                input_text: task,
                provider: &self.provider,
                model: &self.model,
                fallback_profile_id: None,
                origin: RunOriginMetadata {
                    source: Some("project_pm".into()),
                },
                parent_session_id: Some(origin),
                parent_run_id: None,
            },
        )
        .await?;
        sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id,root_run_id) VALUES (?,?,?,?,?,?)")
            .bind(&id).bind(project).bind(&prepared.agent_id).bind(&prepared.session_id).bind(origin).bind(root_run).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,read,state,created_at,queue_key) VALUES (?,'main',?,?,0,'pending',?,?)")
            .bind(&message).bind(&prepared.agent_id).bind(task).bind(&now).bind(&prepared.session_id).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES (?,?)")
            .bind(message)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let _ = self.broadcast.send(json!({"type":"conversation_activity","conversation_id":origin,"source":origin_source,"activity":"user_message"}));
        self.notify.notify_one();
        self.runtime.get_run(&id).await
    }

    pub async fn acknowledgment(&self, run: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT content FROM messages WHERE id=?")
                .bind(format!("project-ack-{run}"))
                .fetch_optional(self.pool.as_ref())
                .await?,
        )
    }

    pub async fn for_message(&self, message: &str) -> Result<Option<ProjectRun>> {
        let row = sqlx::query("SELECT p.* FROM runtime_run_projects p JOIN project_requests q ON q.run_id=p.run_id WHERE q.message_id=?")
            .bind(message).fetch_optional(self.pool.as_ref()).await?;
        Ok(row.map(|r| ProjectRun {
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            agent_id: r.get("agent_id"),
            session_id: r.get("session_id"),
            origin_conversation_id: r.get("origin_conversation_id"),
            root_run_id: r.get("root_run_id"),
        }))
    }

    pub async fn recover(&self) -> Result<()> {
        let rows = sqlx::query("SELECT DISTINCT p.project_id,p.agent_id FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id JOIN project_requests q ON q.run_id=r.id WHERE r.state NOT IN ('completed','failed','aborted')")
            .fetch_all(self.pool.as_ref()).await?;
        for row in rows {
            let project: String = row.get("project_id");
            let agent: String = row.get("agent_id");
            if self.agents.get(&agent).is_none() {
                if let Err(error) = self.team.ensure_pm(&project).await {
                    let runs: Vec<String> = sqlx::query_scalar("SELECT p.run_id FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id WHERE p.project_id=? AND r.state NOT IN ('completed','failed','aborted')")
                        .bind(&project).fetch_all(self.pool.as_ref()).await?;
                    for run in runs {
                        self.runtime
                            .mark_failed(&run, &format!("Project PM recovery failed: {error}"))
                            .await?;
                    }
                }
            }
        }
        sqlx::query("UPDATE agent_messages SET state='processed' WHERE id IN (SELECT q.message_id FROM project_requests q JOIN runtime_runs r ON r.id=q.run_id WHERE r.state IN ('completed','failed','aborted'))")
            .execute(self.pool.as_ref()).await?;
        sqlx::query("UPDATE agent_messages SET state='pending' WHERE state='processing' AND id IN (SELECT q.message_id FROM project_requests q JOIN runtime_runs r ON r.id=q.run_id WHERE r.state NOT IN ('completed','failed','aborted'))")
            .execute(self.pool.as_ref()).await?;
        self.publish_results().await?;
        Ok(())
    }

    pub async fn publish_results(&self) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT r.id,r.state,r.output_text,r.error,r.trace_id,p.project_id,p.agent_id,p.origin_conversation_id,c.source AS origin_source FROM runtime_runs r JOIN runtime_run_projects p ON p.run_id=r.id JOIN project_requests q ON q.run_id=r.id JOIN conversations c ON c.id=p.origin_conversation_id WHERE r.state IN ('completed','failed','aborted') AND NOT EXISTS (SELECT 1 FROM project_result_messages d WHERE d.run_id=r.id) ORDER BY r.created_at LIMIT 100")
            .fetch_all(&mut *tx).await?;
        let mut frames = Vec::new();
        for r in rows {
            let run: String = r.get("id");
            let conversation: String = r.get("origin_conversation_id");
            let origin_source: String = r.get("origin_source");
            let project: String = r.get("project_id");
            let state: String = r.get("state");
            let message = format!("project-result-{run}");
            let output = match state.as_str() {
                "completed" => r
                    .get::<Option<String>, _>("output_text")
                    .unwrap_or_else(|| "Project request completed.".into()),
                "aborted" => "Project request was stopped.".into(),
                _ => format!(
                    "Project request failed: {}",
                    r.get::<Option<String>, _>("error")
                        .unwrap_or_else(|| "PM execution did not complete.".into())
                ),
            };
            let content = format!("[Project](rushdino://projects/{project})\n\n{output}");
            let now = Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)")
                .bind(&message).bind(&conversation).bind(&content).bind(&now).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO project_result_messages (run_id,conversation_id,message_id,created_at) VALUES (?,?,?,?)")
                .bind(&run).bind(&conversation).bind(&message).bind(&now).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&now)
                .bind(&conversation)
                .execute(&mut *tx)
                .await?;
            if let Some(trace) = r.get::<Option<String>, _>("trace_id") {
                for id in [
                    &message,
                    &format!("project-user-{run}"),
                    &format!("project-ack-{run}"),
                ] {
                    sqlx::query("INSERT OR IGNORE INTO trace_message_links (message_id,trace_id,conversation_id,created_at) SELECT id,?,?,? FROM messages WHERE id=?")
                        .bind(&trace).bind(&conversation).bind(&now).bind(id).execute(&mut *tx).await?;
                }
            }
            frames.push(json!({"type":"assistant_message","message_id":message,"run_id":run,"conversation_id":conversation,"source":origin_source,"content":content,"project_id":project}));
        }
        tx.commit().await?;
        for frame in frames {
            let _ = self.broadcast.send(frame);
        }
        Ok(())
    }
}

fn validate_nonempty_request(project: &str, task: &str) -> Result<()> {
    if project.trim().is_empty() || task.trim().is_empty() {
        return Err(AppError::Validation(
            "Project requests require a Project and a nonempty task".into(),
        ));
    }
    Ok(())
}
