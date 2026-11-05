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
    pub origin_session_id: Option<String>,
    pub root_run_id: Option<String>,
    pub(crate) permission_policy: crate::caller::PermissionPolicy,
    pub(crate) permission_task: Option<String>,
}

/// Where a Project request came from: the operator's Main chat, a background
/// conversation, or a Project-bound Studio session.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestOrigin {
    Main,
    Telegram,
    Background,
    Studio,
}

impl RequestOrigin {
    fn source(self) -> &'static str {
        match self {
            Self::Main => "desktop",
            Self::Telegram => "telegram",
            Self::Background => "background",
            Self::Studio => crate::studios::STUDIO_SESSION_SOURCE,
        }
    }
}

/// The coordinator run of a Studio session's request whose answer has not
/// been delivered. Delivery receipts outlive a reset of the session.
const OPEN_STUDIO_REQUEST: &str = "SELECT r.id FROM runtime_runs r \
     JOIN runtime_run_projects rp ON rp.run_id=r.id \
     WHERE rp.origin_conversation_id=? AND r.source='project_main' \
       AND NOT EXISTS (SELECT 1 FROM project_result_messages d WHERE d.run_id=r.id) \
     ORDER BY r.created_at DESC LIMIT 1";

pub fn project_main_session_id(project_id: &str) -> String {
    format!("project-main-{project_id}")
}

pub struct ProjectRequests {
    pub pool: Arc<SqlitePool>,
    /// Bounds a pin taken from a message sent to a Project.
    pub pinned_instructions_max_chars: usize,
    pub team: Arc<ProjectTeam>,
    pub runtime: Arc<AgentRuntime>,
    pub conversation: Arc<ConversationManager>,
    pub notify: Arc<tokio::sync::Notify>,
    pub broadcast: tokio::sync::broadcast::Sender<Value>,
    pub provider: String,
    pub model: String,
    pub model_selection: rushdino_common::config::ModelSelection,
    pub agents: Arc<crate::agent_manager::AgentManager>,
    pub safety: Arc<crate::safety::Safety>,
    pub jev: Option<Arc<rushdino_common::jev::JevClient>>,
}

struct PreparedProjectRequest {
    project_name: String,
    agent_id: String,
    session_id: String,
    title: String,
    provider: String,
    model: String,
    profile_id: Option<String>,
    model_selection: rushdino_common::config::ModelSelection,
    thinking_level: Option<rushdino_providers::types::ThinkingLevel>,
    selected_skills: Vec<crate::skill_manager::LoadedSkill>,
}

fn thinking_level_key(level: &rushdino_providers::types::ThinkingLevel) -> &'static str {
    use rushdino_providers::types::ThinkingLevel;
    match level {
        ThinkingLevel::Off => "off",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
        ThinkingLevel::Max => "max",
        ThinkingLevel::Adaptive => "adaptive",
    }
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
        self.enqueue_with_overrides(
            project,
            origin,
            session,
            task,
            root_run,
            save_user_message,
            crate::engine::AssistantRunOverrides::default(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_with_overrides(
        &self,
        project: &str,
        origin: &str,
        session: &str,
        task: &str,
        root_run: Option<&str>,
        save_user_message: bool,
        overrides: crate::engine::AssistantRunOverrides,
    ) -> Result<RunSnapshot> {
        self.enqueue_from_caller_with_overrides(
            project,
            origin,
            session,
            task,
            root_run,
            save_user_message,
            overrides,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enqueue_from_caller_with_overrides(
        &self,
        project: &str,
        origin: &str,
        session: &str,
        task: &str,
        root_run: Option<&str>,
        save_user_message: bool,
        overrides: crate::engine::AssistantRunOverrides,
        caller: Option<&crate::caller::Caller>,
    ) -> Result<RunSnapshot> {
        let permission_policy = caller
            .map(|caller| caller.permission_policy)
            .unwrap_or(overrides.permission_policy);
        let permission_task = caller.map_or_else(
            || Some(task.to_owned()),
            |caller| caller.permission_task.clone(),
        );
        let conversation = self
            .conversation
            .get_owned_conversation("local", origin)
            .await
            .map_err(|error| match error {
                AppError::NotFound(_) => main_only(),
                error => error,
            })?;
        let is_main = origin == DESKTOP_CONVERSATION_ID
            && conversation.source == "desktop"
            && conversation.project_id.is_none();
        let is_telegram = if conversation.source == "telegram" && conversation.project_id.is_none()
        {
            if let Some(caller) = caller.filter(|caller| caller.is_main()) {
                let bound_origin = caller
                    .root_conversation
                    .as_deref()
                    .or(caller.conversation.as_deref());
                let run = caller.root_run.as_deref().or(caller.run.as_deref());
                let direct = bound_origin == Some(origin) && sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM runtime_runs r JOIN telegram_updates u ON u.run_id=r.id OR (u.run_id IS NULL AND r.session_id='telegram:'||u.bot_id||':'||u.update_id) JOIN telegram_chat_bindings b ON b.bot_id=u.bot_id AND b.chat_id=u.chat_id AND b.user_id=u.user_id AND b.conversation_id=u.conversation_id WHERE r.id=? AND r.conversation_id=? AND u.conversation_id=? AND u.chat_type='private' AND r.state='running' AND r.abort_requested=0)"
                ).bind(run).bind(origin).bind(origin).fetch_one(self.pool.as_ref()).await?;
                let project_main = bound_origin == Some(origin) && caller.project.as_deref() == Some(project)
                    && sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM runtime_runs r JOIN runtime_run_projects rp ON rp.run_id=r.id JOIN telegram_chat_bindings b ON b.conversation_id=rp.origin_conversation_id WHERE r.id=? AND r.state='running' AND r.abort_requested=0 AND r.source='project_main' AND rp.project_id=? AND rp.agent_id='main' AND rp.origin_conversation_id=? AND b.chat_id=b.user_id AND b.chat_id>0 AND NOT EXISTS(SELECT 1 FROM telegram_group_bindings g WHERE g.conversation_id=b.conversation_id))"
                    ).bind(caller.run.as_deref()).bind(project).bind(origin).fetch_one(self.pool.as_ref()).await?;
                direct || project_main
            } else {
                false
            }
        } else {
            false
        };
        if let Some(caller) = caller.filter(|caller| caller.is_main()) {
            if let Some(bound) = caller
                .root_conversation
                .as_deref()
                .or(caller.conversation.as_deref())
            {
                if bound != origin {
                    return Err(main_only());
                }
            }
        }
        let is_main = is_main || is_telegram;
        let is_background = conversation.source == "background"
            && conversation.project_id.as_deref() == Some(project)
            && session == origin;
        if !is_main && !is_background {
            return Err(main_only());
        }
        let overrides = self
            .inherit_parent_model_choice(root_run, overrides)
            .await?;
        let prepared = self.prepare_request(project, task, overrides).await?;
        self.enqueue_prepared(
            project,
            origin,
            session,
            task,
            root_run,
            save_user_message,
            if is_telegram {
                RequestOrigin::Telegram
            } else if is_main {
                RequestOrigin::Main
            } else {
                RequestOrigin::Background
            },
            prepared,
            permission_policy,
            permission_task,
        )
        .await
    }

    /// Sends a message in a Project-bound Studio session to the Project's Main.
    /// The session holds one open request at a time and gets no
    /// acknowledgement, so the app hears one answer per message.
    pub async fn enqueue_studio(
        &self,
        session: &crate::studios::StudioSession,
        task: &str,
        overrides: crate::engine::AssistantRunOverrides,
    ) -> Result<RunSnapshot> {
        let project = session.project_id.as_deref().ok_or_else(|| {
            AppError::Validation("the Studio session is not bound to a Project".into())
        })?;
        let origin = &session.conversation_id;
        let permission_policy = overrides.permission_policy;
        let permission_task = None;
        let prepared = self.prepare_request(project, task, overrides).await?;
        self.enqueue_prepared(
            project,
            origin,
            origin,
            task,
            None,
            true,
            RequestOrigin::Studio,
            prepared,
            permission_policy,
            permission_task,
        )
        .await
    }

    /// The coordinator run of the open request from a Studio session, which
    /// holds the session until its answer is delivered.
    pub async fn open_studio_request(&self, origin: &str) -> Result<Option<RunSnapshot>> {
        let run: Option<String> = sqlx::query_scalar(OPEN_STUDIO_REQUEST)
            .bind(origin)
            .fetch_optional(self.pool.as_ref())
            .await?;
        match run {
            Some(run) => Ok(Some(self.runtime.get_run(&run).await?)),
            None => Ok(None),
        }
    }

    /// A Main-originated Project dispatch should keep the concrete model that
    /// Main already selected for its current turn. The Project request runs
    /// asynchronously, so leaving it Automatic would route it again later and
    /// could silently switch models after the parent run has completed.
    async fn inherit_parent_model_choice(
        &self,
        root_run: Option<&str>,
        mut overrides: crate::engine::AssistantRunOverrides,
    ) -> Result<crate::engine::AssistantRunOverrides> {
        let has_explicit_choice = overrides.model_selection.is_some()
            || overrides.provider.is_some()
            || overrides.provider_name.is_some()
            || overrides.model.is_some()
            || overrides.profile_id.is_some();
        let Some(root_run) = root_run.filter(|_| !has_explicit_choice) else {
            return Ok(overrides);
        };

        let parent = sqlx::query(
            "SELECT provider,model,fallback_profile_id FROM runtime_runs \
             WHERE id=? AND state='running'",
        )
        .bind(root_run)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some(parent) = parent else {
            return Ok(overrides);
        };

        overrides.provider = crate::model_choice::current_provider();
        overrides.provider_name = Some(parent.get("provider"));
        overrides.model = Some(parent.get("model"));
        overrides.profile_id = parent.get("fallback_profile_id");
        overrides.model_selection = Some(rushdino_common::config::ModelSelection::Manual);
        overrides.thinking_level = crate::model_choice::current_thinking_level();
        Ok(overrides)
    }

    pub async fn enqueue_background(
        &self,
        project: &str,
        task: &str,
        title: Option<&str>,
        overrides: crate::engine::AssistantRunOverrides,
    ) -> Result<RunSnapshot> {
        let permission_policy = overrides.permission_policy;
        let permission_task = Some(task.to_owned());
        let mut prepared = self.prepare_request(project, task, overrides).await?;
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
        crate::engine_background::say_delegation_unavailable(&self.conversation, &conversation.id)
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
                RequestOrigin::Background,
                prepared,
                permission_policy,
                permission_task,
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

    async fn prepare_request(
        &self,
        project: &str,
        task: &str,
        overrides: crate::engine::AssistantRunOverrides,
    ) -> Result<PreparedProjectRequest> {
        validate_nonempty_request(project, task)?;
        let current_provider = crate::model_choice::current_provider();
        let project_name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
            .bind(project)
            .fetch_optional(self.pool.as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("Project {project} not found")))?;
        let project_link = format!("rushdino://projects/{project}");
        let task_title = task
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.contains(&project_link))
            .unwrap_or(task);
        let title = crate::engine_bootstrap::title_from(task_title).to_owned();
        if self.safety.kill_switch.engaged() {
            return Err(AppError::Validation(
                "Project work is paused by the safety kill switch".into(),
            ));
        }
        let provider = overrides.provider_name.or_else(|| {
            overrides
                .provider
                .as_deref()
                .or(current_provider.as_deref())
                .map(rushdino_providers::Provider::label)
                .map(str::to_owned)
        });
        let model = overrides.model.or_else(|| {
            overrides
                .provider
                .as_deref()
                .or(current_provider.as_deref())
                .map(|provider| provider.model().to_owned())
        });
        Ok(PreparedProjectRequest {
            project_name,
            agent_id: "main".into(),
            session_id: project_main_session_id(project),
            title,
            provider: provider.unwrap_or_else(|| self.provider.clone()),
            model: model.unwrap_or_else(|| self.model.clone()),
            profile_id: overrides.profile_id,
            model_selection: overrides.model_selection.unwrap_or(self.model_selection),
            thinking_level: overrides.thinking_level,
            selected_skills: overrides.selected_skills,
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
        origin_kind: RequestOrigin,
        prepared: PreparedProjectRequest,
        permission_policy: crate::caller::PermissionPolicy,
        permission_task: Option<String>,
    ) -> Result<RunSnapshot> {
        self.conversation
            .create_agent_conversation_with_id(
                &prepared.session_id,
                &format!("Main: {}", prepared.project_name),
            )
            .await?;
        let bound = sqlx::query(
            "UPDATE conversations SET project_id=? WHERE id=? AND owner_id='local' AND kind='agent' AND source='agent' AND (project_id IS NULL OR project_id=?)",
        )
        .bind(project)
        .bind(&prepared.session_id)
        .bind(project)
        .execute(self.pool.as_ref())
        .await?;
        if bound.rows_affected() != 1 {
            return Err(AppError::Conflict(
                "Could not bind Project Main conversation to Project".into(),
            ));
        }
        let previous_reply = if save_user_message {
            crate::follow_up_pins::previous_reply(self.pool.as_ref(), origin).await?
        } else {
            None
        };
        let id = Uuid::new_v4().to_string();
        let message = Uuid::new_v4().to_string();
        let sent_at = Utc::now();
        let now = sent_at.to_rfc3339();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let studio = origin_kind == RequestOrigin::Studio;
        if studio
            && sqlx::query_scalar::<_, bool>(&format!("SELECT EXISTS({OPEN_STUDIO_REQUEST})"))
                .bind(origin)
                .fetch_one(&mut *tx)
                .await?
        {
            return Err(AppError::Conflict(
                "Main is still working on this Studio session's last request".into(),
            ));
        }
        if save_user_message {
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'user',?,?)")
                .bind(format!("project-user-{id}")).bind(origin).bind(task).bind(&now).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&now)
                .bind(origin)
                .execute(&mut *tx)
                .await?;
            if !studio {
                let name = prepared
                    .project_name
                    .replace('\\', "\\\\")
                    .replace('[', "\\[")
                    .replace(']', "\\]")
                    .replace('\n', " ");
                sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)")
                    .bind(format!("project-ack-{id}")).bind(origin).bind(format!("Main is coordinating this Project request. [{name}](rushdino://projects/{project})")).bind(&now).execute(&mut *tx).await?;
            }
        }
        AgentRuntime::insert_assistant_run_in(
            &mut tx,
            &id,
            AssistantRunParams {
                session_id: &prepared.session_id,
                conversation_id: &prepared.session_id,
                title: &prepared.title,
                input_text: task,
                provider: &prepared.provider,
                model: &prepared.model,
                fallback_profile_id: prepared.profile_id.as_deref(),
                origin: RunOriginMetadata {
                    source: Some("project_main".into()),
                },
                parent_session_id: Some(origin),
                parent_run_id: root_run,
                selected_skills: &prepared.selected_skills,
            },
        )
        .await?;
        sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id,root_run_id) VALUES (?,?,?,?,?,?)")
            .bind(&id).bind(project).bind(&prepared.agent_id).bind(&prepared.session_id).bind(origin).bind(root_run).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,read,state,created_at,queue_key,permission_policy,permission_task) VALUES (?,'main',?,?,0,'pending',?,?,?,?)")
            .bind(&message).bind(&prepared.agent_id).bind(task).bind(&now).bind(&prepared.session_id).bind(crate::agent_message_store::policy_key(permission_policy)).bind(&permission_task).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO project_requests (message_id,run_id,model_selection,thinking_level,origin_session_id) VALUES (?,?,?,?,?)")
            .bind(message)
            .bind(&id)
            .bind(match prepared.model_selection {
                rushdino_common::config::ModelSelection::Manual => "manual",
                rushdino_common::config::ModelSelection::Auto => "auto",
            })
            .bind(prepared.thinking_level.as_ref().map(thinking_level_key))
            .bind(session)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        crate::follow_up_pins::spawn(
            &self.pool,
            &self.jev,
            self.pinned_instructions_max_chars,
            previous_reply,
            crate::follow_up_pins::Spoken {
                conversation_id: origin,
                message_id: &format!("project-user-{id}"),
                text: task,
                said_at: sent_at,
                project: Some(project),
            },
        );
        let _ = self.broadcast.send(json!({"type":"conversation_activity","conversation_id":origin,"source":origin_kind.source(),"activity":"user_message"}));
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
        load_project_run(self.pool.as_ref(), message).await
    }

    pub async fn is_active_main_run(
        &self,
        run_id: &str,
        project_id: &str,
        session_id: &str,
    ) -> Result<bool> {
        let expected_session = project_main_session_id(project_id);
        if session_id != expected_session {
            return Ok(false);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM runtime_runs r \
             JOIN runtime_run_projects rp ON rp.run_id=r.id \
             JOIN project_requests q ON q.run_id=r.id \
             JOIN conversations c ON c.id=r.conversation_id \
             WHERE r.id=? AND r.source='project_main' AND r.state NOT IN ('completed','failed','aborted') \
               AND r.session_id=? AND r.conversation_id=? AND c.project_id=? \
               AND rp.project_id=? AND rp.agent_id='main' AND rp.session_id=?)",
        )
        .bind(run_id)
        .bind(&expected_session)
        .bind(&expected_session)
        .bind(project_id)
        .bind(project_id)
        .bind(&expected_session)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub async fn recover(&self) -> Result<()> {
        let rows = sqlx::query("SELECT DISTINCT p.run_id,p.project_id,p.agent_id,r.source FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id JOIN project_requests q ON q.run_id=r.id WHERE r.state NOT IN ('completed','failed','aborted')")
            .fetch_all(self.pool.as_ref()).await?;
        for row in rows {
            let run_id: String = row.get("run_id");
            let project: String = row.get("project_id");
            let agent: String = row.get("agent_id");
            let source: Option<String> = row.get("source");
            if source.as_deref() == Some("project_main") {
                let expected_session = project_main_session_id(&project);
                let valid_main_binding = self
                    .has_valid_main_binding(&run_id, &project, &expected_session)
                    .await?;
                if !valid_main_binding {
                    self.runtime
                        .mark_failed(
                            &run_id,
                            "Project Main run binding is invalid; transcript retained for recovery review.",
                        )
                        .await?;
                }
                continue;
            }
            let valid_legacy_assignment = self
                .team
                .pm_for_run(&project, &agent, &run_id)
                .await?
                .is_some()
                && self.agents.get(&agent).is_some();
            if !valid_legacy_assignment {
                self.runtime
                    .mark_failed(
                        &run_id,
                        "Legacy Project PM assignment is unavailable; transcript retained for recovery review.",
                    )
                    .await?;
            }
        }
        sqlx::query("UPDATE agent_messages SET state='processed' WHERE id IN (SELECT q.message_id FROM project_requests q JOIN runtime_runs r ON r.id=q.run_id WHERE r.state IN ('completed','failed','aborted'))")
            .execute(self.pool.as_ref()).await?;
        sqlx::query("UPDATE agent_messages SET state='pending' WHERE state='processing' AND id IN (SELECT q.message_id FROM project_requests q JOIN runtime_runs r ON r.id=q.run_id WHERE r.state NOT IN ('completed','failed','aborted'))")
            .execute(self.pool.as_ref()).await?;
        self.publish_results().await?;
        Ok(())
    }

    async fn has_valid_main_binding(
        &self,
        run_id: &str,
        project_id: &str,
        expected_session: &str,
    ) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM runtime_runs r \
             JOIN runtime_run_projects rp ON rp.run_id=r.id \
             JOIN project_requests q ON q.run_id=r.id \
             JOIN conversations c ON c.id=r.conversation_id \
             WHERE r.id=? AND r.source='project_main' \
               AND r.state NOT IN ('completed','failed','aborted') \
               AND r.session_id=? AND r.conversation_id=? AND c.project_id=? \
               AND rp.project_id=? AND rp.agent_id='main' AND rp.session_id=?)",
        )
        .bind(run_id)
        .bind(expected_session)
        .bind(expected_session)
        .bind(project_id)
        .bind(project_id)
        .bind(expected_session)
        .fetch_one(self.pool.as_ref())
        .await?)
    }

    pub async fn publish_results(&self) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT r.id,r.source,r.state,r.output_text,r.error,r.trace_id,r.input_text,p.project_id,p.agent_id,p.origin_conversation_id,c.source AS origin_source FROM runtime_runs r JOIN runtime_run_projects p ON p.run_id=r.id JOIN project_requests q ON q.run_id=r.id JOIN conversations c ON c.id=p.origin_conversation_id WHERE r.state IN ('completed','failed','aborted') AND NOT EXISTS (SELECT 1 FROM project_result_messages d WHERE d.run_id=r.id) AND NOT EXISTS (SELECT 1 FROM project_result_synthesis s WHERE s.project_run_id=r.id) ORDER BY r.created_at LIMIT 100")
            .fetch_all(&mut *tx).await?;
        let mut frames = Vec::new();
        for r in rows {
            let run: String = r.get("id");
            let conversation: String = r.get("origin_conversation_id");
            let origin_source: String = r.get("origin_source");
            let project: String = r.get("project_id");
            let state: String = r.get("state");
            if r.get::<Option<String>, _>("source").as_deref() == Some("project_pm") {
                ProjectTeam::retire_legacy_pm_in(
                    &mut tx,
                    &project,
                    &r.get::<String, _>("agent_id"),
                )
                .await?;
            }
            let message = format!("project-result-{run}");
            let output = match state.as_str() {
                "completed" => r
                    .get::<Option<String>, _>("output_text")
                    .unwrap_or_else(|| "Project request completed.".into()),
                "aborted" => "Project request was stopped.".into(),
                _ => format!(
                    "Project request failed: {}",
                    r.get::<Option<String>, _>("error")
                        .unwrap_or_else(|| "Main execution did not complete.".into())
                ),
            };
            if origin_source != "background" {
                let input = json!({
                    "project_id": project,
                    "project_run_id": run,
                    "request": r.get::<Option<String>, _>("input_text"),
                    "state": state,
                    "report": output
                })
                .to_string();
                sqlx::query("INSERT INTO project_result_synthesis (project_run_id,conversation_id,input_text,created_at) VALUES (?,?,?,?)")
                    .bind(&run).bind(&conversation).bind(input).bind(Utc::now().to_rfc3339())
                    .execute(&mut *tx).await?;
                if let Some(trace) = r.get::<Option<String>, _>("trace_id") {
                    for id in [format!("project-user-{run}"), format!("project-ack-{run}")] {
                        sqlx::query("INSERT OR IGNORE INTO trace_message_links (message_id,trace_id,conversation_id,created_at) SELECT id,?,?,? FROM messages WHERE id=?")
                            .bind(&trace).bind(&conversation).bind(Utc::now().to_rfc3339()).bind(id).execute(&mut *tx).await?;
                    }
                }
                continue;
            }
            let content = format!("[Project](rushdino://projects/{project})\n\n{output}");
            let now = Utc::now().to_rfc3339();
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)")
                .bind(&message).bind(&conversation).bind(&content).bind(&now).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO project_result_messages (run_id,conversation_id,message_id,created_at) VALUES (?,?,?,?)")
                .bind(&run).bind(&conversation).bind(&message).bind(&now).execute(&mut *tx).await?;
            rushdino_common::user_notifications::record_outcome(&mut tx, &message).await?;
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

async fn load_project_run(pool: &SqlitePool, message: &str) -> Result<Option<ProjectRun>> {
    let row = sqlx::query("SELECT p.*,q.origin_session_id,m.permission_policy,CASE WHEN c.source IS NULL OR c.source IN ('studio', 'telegram') THEN NULL ELSE m.permission_task END AS permission_task FROM runtime_run_projects p JOIN project_requests q ON q.run_id=p.run_id JOIN agent_messages m ON m.id=q.message_id LEFT JOIN conversations c ON c.id=p.origin_conversation_id WHERE q.message_id=?")
            .bind(message).fetch_optional(pool).await?;
    row.map(|r| {
        Ok(ProjectRun {
            run_id: r.get("run_id"),
            project_id: r.get("project_id"),
            agent_id: r.get("agent_id"),
            session_id: r.get("session_id"),
            origin_conversation_id: r.get("origin_conversation_id"),
            origin_session_id: r.get("origin_session_id"),
            root_run_id: r.get("root_run_id"),
            permission_task: r.try_get("permission_task")?,
            permission_policy: crate::agent_message_store::policy_from_db(
                &r.try_get::<String, _>("permission_policy")?,
            )?,
        })
    })
    .transpose()
}

fn validate_nonempty_request(project: &str, task: &str) -> Result<()> {
    if project.trim().is_empty() || task.trim().is_empty() {
        return Err(AppError::Validation(
            "Project requests require a Project and a nonempty task".into(),
        ));
    }
    Ok(())
}

/// A Project request from anywhere but Main or its own background run; the
/// model cannot fix this by changing arguments, so it is a refusal.
fn main_only() -> AppError {
    AppError::Refused {
        kind: rushdino_common::RefusalKind::Invalid,
        code: "main_only",
        message: "Project requests require Main or a matching background conversation; \
                  ask the user to send this from Main"
            .into(),
    }
}

#[cfg(test)]
#[path = "project_requests_tests.rs"]
mod tests;
