use super::{
    workflow_store::graph::{GraphAction, GraphAdmission, GraphCommand},
    OrchestrationService,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use std::sync::{Arc, Weak};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KillSwitchChange {
    #[serde(flatten)]
    state: rushdino_agent::safety::KillSwitchState,
    paused_workflows: Vec<String>,
    resumed_workflows: Vec<String>,
}

impl OrchestrationService {
    pub(crate) async fn inspect_scheduled_workflow(&self, work: &str) -> Result<Value> {
        self.store
            .graph_get(self.graph_owner()?, work)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn start_scheduled_workflow(
        &self,
        template: &str,
        cron_run: &str,
        input: Option<&str>,
    ) -> Result<Value> {
        if cron_run.is_empty() || cron_run.len() > 128 || input.is_some_and(|s| s.len() > 8192) {
            return Err(AppError::Validation(
                "invalid scheduled workflow input".into(),
            ));
        }
        let digest =
            rushdino_common::orchestration::command_digest("scheduled_work", &(template, cron_run))
                .map_err(|_| AppError::Validation("invalid scheduled identity".into()))?;
        let work = format!("work_{}", &digest[..32]);
        // A cron receipt can survive a crash before recording its Workflow ID. Recover
        // the admitted snapshot by deterministic identity before reading a template
        // that the operator may since have revised.
        match self.store.graph_get(self.graph_owner()?, &work).await {
            Ok(existing) => {
                self.link_scheduled(&work, template, None).await?;
                if existing["state"] != "queued"
                    || existing["reason"] != "draft"
                    || existing["workflowVersion"] != 1
                {
                    return Ok(existing);
                }
                return self
                    .execute_graph_command(
                        &work,
                        &GraphCommand {
                            action: GraphAction::Start,
                            command_id: format!("cron-{cron_run}-start"),
                            expected_version: 1,
                            graph: None,
                            reason: None,
                        },
                        None,
                        None,
                    )
                    .await;
            }
            Err(super::workflow_store::StoreError::NotFound) => {}
            Err(error) => return Err(store_error(error)),
        }
        let detail =
            self.inspect_scheduled_workflow(template)
                .await
                .map_err(|error| match error {
                    AppError::NotFound(_) => AppError::NotFound(format!(
                        "scheduled Workflow template {template} no longer exists"
                    )),
                    other => other,
                })?;
        let mut graph: rushdino_common::orchestration::WorkflowGraph =
            serde_json::from_value(detail["graph"].clone())
                .map_err(|_| AppError::Validation("invalid stored graph".into()))?;
        if let Some(input) = input.filter(|s| !s.is_empty()) {
            graph.objective.push_str("\nScheduled input:\n");
            graph.objective.push_str(input);
        }
        let conversation = detail["conversationId"].as_str();
        let project = super::workflow_specs::admit_scheduled(
            self.store.pool(),
            &self.specs(),
            template,
            conversation.unwrap_or_default(),
            &mut graph,
        )
        .await
        .map_err(|error| match error {
            AppError::Validation(message) => AppError::Validation(format!(
                "{message}; revise the scheduled Workflow {template}"
            )),
            other => other,
        })?;
        let created = self
            .execute_graph_command(
                &work,
                &GraphCommand {
                    action: GraphAction::Create,
                    command_id: format!("cron-{cron_run}-create"),
                    expected_version: 0,
                    graph: Some(graph),
                    reason: None,
                },
                conversation,
                Some(cron_run),
            )
            .await?;
        self.link_scheduled(&work, template, project.as_deref())
            .await?;
        self.execute_graph_command(
            &work,
            &GraphCommand {
                action: GraphAction::Start,
                command_id: format!("cron-{cron_run}-start"),
                expected_version: created["workflowVersion"]
                    .as_u64()
                    .ok_or_else(|| AppError::Validation("missing workflow version".into()))?,
                graph: None,
                reason: None,
            },
            None,
            None,
        )
        .await
    }
    /// Attributes a scheduled copy to its template's Projects.
    async fn link_scheduled(
        &self,
        work: &str,
        template: &str,
        project: Option<&str>,
    ) -> Result<()> {
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT OR IGNORE INTO project_workflows (project_id, work_id, created_at) \
             SELECT project_id, ?, ? FROM project_workflows WHERE work_id = ?",
        )
        .bind(work)
        .bind(&now)
        .bind(template)
        .execute(self.store.pool())
        .await?;
        if let Some(project) = project {
            sqlx::query(
                "INSERT OR IGNORE INTO project_workflows (project_id, work_id, created_at) VALUES (?, ?, ?)",
            )
            .bind(project)
            .bind(work)
            .bind(&now)
            .execute(self.store.pool())
            .await?;
        }
        sqlx::query(
            "INSERT OR IGNORE INTO work_project_context (work_id,project_id,agent_id) \
             SELECT ?,project_id,agent_id FROM work_project_context WHERE work_id=?",
        )
        .bind(work)
        .bind(template)
        .execute(self.store.pool())
        .await?;
        if let Some(project) = project {
            sqlx::query(
                "INSERT OR IGNORE INTO work_project_context (work_id,project_id,agent_id) VALUES (?,?,NULL)",
            )
            .bind(work)
            .bind(project)
            .execute(self.store.pool())
            .await?;
        }
        Ok(())
    }

    /// Where a new Workflow's provider comes from; it pins that profile and model at creation.
    pub(crate) fn set_background(
        &self,
        source: Arc<dyn rushdino_agent::background_model::BackgroundProviderSource>,
    ) {
        let _ = self.background.set(source);
    }

    pub(crate) fn graph_owner(&self) -> Result<&str> {
        Ok(&self.operator_id)
    }

    pub(crate) async fn execute_graph_command(
        &self,
        work: &str,
        command: &GraphCommand,
        conversation: Option<&str>,
        source_run: Option<&str>,
    ) -> Result<Value> {
        self.execute_graph_command_bound(work, command, conversation, source_run, None)
            .await
    }

    pub(crate) async fn create_project_graph(
        &self,
        work: &str,
        command: &GraphCommand,
        conversation: &str,
        source_run: Option<&str>,
        project: &str,
        agent: Option<&str>,
    ) -> Result<Value> {
        if command.action != GraphAction::Create {
            return Err(AppError::Validation("create action required".into()));
        }
        let path: Option<String> = sqlx::query_scalar("SELECT path FROM projects WHERE id=?")
            .bind(project)
            .fetch_optional(self.store.pool())
            .await?;
        let path = path.ok_or_else(|| AppError::NotFound("Project not found".into()))?;
        let graph = command
            .graph
            .as_ref()
            .ok_or_else(|| AppError::Validation("graph required".into()))?;
        if path.trim().is_empty()
            && graph.nodes.iter().any(|node| {
                node.capability
                    == rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
            })
        {
            return Err(AppError::Validation(
                "Set the Project workspace path before creating an Agent task".into(),
            ));
        }
        super::workflow_specs::admit_for_project(&self.specs(), project, graph).await?;
        self.validate_graph_agents(graph)?;
        let mut result = self
            .execute_graph_command_bound(
                work,
                command,
                Some(conversation),
                source_run,
                Some((project, agent)),
            )
            .await?;
        result["projectId"] = json!(project);
        Ok(result)
    }

    pub(crate) fn validate_graph_agents(
        &self,
        graph: &rushdino_common::orchestration::WorkflowGraph,
    ) -> Result<()> {
        if graph.nodes.iter().any(|node| {
            node.capability == rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
                && node
                    .agent_id
                    .as_deref()
                    .is_none_or(|id| id.trim().is_empty())
        }) {
            return Err(AppError::Validation(
                "Agent session nodes require an agentId".into(),
            ));
        }
        for id in graph
            .nodes
            .iter()
            .filter(|node| {
                node.capability
                    == rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
            })
            .filter_map(|node| node.agent_id.as_deref())
        {
            let engine = self
                .runtime
                .get()
                .and_then(Weak::upgrade)
                .and_then(|runtime| runtime.engine_opt())
                .ok_or_else(|| {
                    AppError::Validation("runtime unavailable for Agent admission".into())
                })?;
            if engine.get_agent_template(id).is_none() {
                return Err(AppError::NotFound(format!("unknown Agent: {id}")));
            }
        }
        Ok(())
    }

    async fn execute_graph_command_bound(
        &self,
        work: &str,
        command: &GraphCommand,
        conversation: Option<&str>,
        source_run: Option<&str>,
        project: Option<(&str, Option<&str>)>,
    ) -> Result<Value> {
        let owner = self.graph_owner()?;
        if self.graph_ownership.is_none() {
            return Err(AppError::Validation(
                "workflow dispatcher is owned by another server".into(),
            ));
        }
        let pinned = if command.action == GraphAction::Create
            && command
                .graph
                .as_ref()
                .is_some_and(|g| g.schema_version == 4)
        {
            // A script Workflow needs no provider; `agent.run` sessions use the one connected
            // at admission (ADR 0056).
            let resolved = match self.background.get() {
                Some(source) => source.resolve().await.ok(),
                None => None,
            };
            Some(resolved.map_or_else(
                || ("script".to_owned(), "script".to_owned()),
                |resolved| (resolved.profile_id, resolved.provider.model().to_owned()),
            ))
        } else if command.action == GraphAction::Create {
            let source = self
                .background
                .get()
                .ok_or_else(|| AppError::Provider("Connect a provider to start".into()))?;
            let resolved = source.resolve().await?;
            Some((resolved.profile_id, resolved.provider.model().to_owned()))
        } else {
            None
        };
        let admission = match &pinned {
            Some((profile, model)) => Some(GraphAdmission {
                project_id: project.map(|p| p.0),
                project_agent_id: project.and_then(|p| p.1),
                conversation_id: conversation
                    .ok_or_else(|| AppError::Validation("source conversation required".into()))?,
                source_run_id: source_run,
                provider_profile_id: profile,
                model,
            }),
            None => None,
        };
        let epoch = self.admission_epoch(command.action, work).await?;
        let result = self
            .store
            .graph_command(owner, work, command, admission, epoch.as_deref())
            .await
            .map_err(store_error)?;
        if command.action == GraphAction::Cancel {
            if let Some(commands) = self.commands.get() {
                commands.cancel_workflow_scripts(work).await?;
            }
        }
        Ok(result)
    }

    /// The Epoch a Start admits the Run with: the prompts as they are now.
    pub(crate) async fn admission_epoch(
        &self,
        action: GraphAction,
        work: &str,
    ) -> Result<Option<String>> {
        if action != GraphAction::Start {
            return Ok(None);
        }
        let Some(engine) = self
            .runtime
            .get()
            .and_then(Weak::upgrade)
            .and_then(|runtime| runtime.engine_opt())
        else {
            return Ok(None);
        };
        let project: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
                .bind(work)
                .fetch_optional(self.store.pool())
                .await?;
        Ok(Some(
            engine.capture_project_run_epoch(project.as_deref()).await?,
        ))
    }

    /// Engaging pauses executing Workflows; releasing resumes only those it paused.
    /// Engages or releases the kill switch. An agent (its caller token, ADR 0061) may engage it
    /// for safety but never release it (ADR 0063).
    pub(crate) async fn set_kill_switch(
        &self,
        engaged: bool,
        actor: &str,
        agent: Option<&rushdino_agent::caller::Caller>,
    ) -> Result<KillSwitchChange> {
        let actor = match agent {
            Some(_) if !engaged => {
                return Err(AppError::Refused {
                    kind: rushdino_common::RefusalKind::Forbidden,
                    code: "operator_only",
                    message: "only the operator can release the kill switch".to_owned(),
                })
            }
            Some(agent) => format!("agent:{}", agent.actor),
            None => actor.to_owned(),
        };
        let state = self.safety.kill_switch.set(engaged, &actor).await?;
        let (paused_workflows, resumed_workflows) = self.apply_kill_switch(engaged).await?;
        Ok(KillSwitchChange {
            state,
            paused_workflows,
            resumed_workflows,
        })
    }

    pub(super) async fn apply_kill_switch(
        &self,
        engaged: bool,
    ) -> Result<(Vec<String>, Vec<String>)> {
        Ok(if engaged {
            let paused = self.store.graph_pause_for_kill_switch().await;
            (paused.map_err(store_error)?, Vec::new())
        } else {
            let resumed = self.store.graph_resume_after_kill_switch().await;
            (Vec::new(), resumed.map_err(store_error)?)
        })
    }
}

pub(super) fn store_error(error: super::workflow_store::StoreError) -> AppError {
    match error {
        super::workflow_store::StoreError::NotFound => {
            AppError::NotFound("workflow not found".into())
        }
        super::workflow_store::StoreError::Conflict(code) => AppError::Conflict(code.into()),
        super::workflow_store::StoreError::Unavailable(error) => AppError::Db(Box::new(error)),
        other => AppError::Validation(other.to_string()),
    }
}

#[cfg(test)]
#[path = "workflow_service_tests.rs"]
mod tests;
