use super::{
    workflow_store::graph::{GraphAction, GraphAdmission, GraphCommand},
    OrchestrationService,
};
use rushdino_agent::WorkflowToolContext;
use rushdino_common::{AppError, RefusalKind, Result};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::{Arc, Weak};

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KillSwitchChange {
    #[serde(flatten)]
    state: rushdino_agent::safety::KillSwitchState,
    paused_workflows: Vec<String>,
    resumed_workflows: Vec<String>,
}

pub(super) struct ProjectRunAuthority {
    pub(super) project_id: String,
    pub(super) agent_id: String,
    pub(super) origin_conversation_id: String,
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
        self.operator_id.as_deref().ok_or_else(|| {
            AppError::Validation("workflow requires configured operator authentication".into())
        })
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
            Some(("script".to_owned(), "script".to_owned()))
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

    pub(crate) async fn graph_tool(
        &self,
        context: WorkflowToolContext,
        mut args: Value,
    ) -> Result<Value> {
        let owner = self.graph_owner()?;
        if args.get("reason").is_some() {
            return Err(AppError::Validation(
                "pause reasons are set by the system".into(),
            ));
        }
        if args["action"] == "reconcile" {
            return Err(AppError::Validation(
                "reconciliation requires the operator control screen".into(),
            ));
        }
        // A persisted Project run takes precedence over conversation-based
        // access, because a PM run's origin is Main or a background session.
        let project_run = self.project_run_authority(&context).await?;
        let conversation = project_run
            .as_ref()
            .map(|run| run.origin_conversation_id.as_str())
            .unwrap_or(&context.conversation_id);
        let row = sqlx::query(
            "SELECT source,project_id FROM conversations WHERE id=? AND owner_id='local' AND kind='user'",
        )
        .bind(conversation)
        .fetch_optional(self.store.pool())
        .await?
        .ok_or_else(|| AppError::Validation("workflow requires a user conversation".into()))?;
        let source: String = row.get("source");
        let conversation_project: Option<String> = row.get("project_id");
        let local = project_run.is_none() && source == "desktop" && conversation_project.is_none();
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action required".into()))?
            .to_owned();
        let requested_project = if action == "create" {
            match args.get("projectId") {
                Some(Value::String(project)) if !project.trim().is_empty() => {
                    Some(project.to_owned())
                }
                Some(_) => {
                    return Err(AppError::Validation(
                        "projectId must be a non-empty string".into(),
                    ));
                }
                None => None,
            }
        } else {
            None
        };
        let expected_project = project_run
            .as_ref()
            .map(|run| run.project_id.as_str())
            .or(conversation_project.as_deref());
        if action == "create"
            && project_run.as_ref().is_some_and(|run| {
                conversation_project
                    .as_deref()
                    .is_some_and(|project| project != run.project_id)
            })
        {
            return Err(AppError::Validation(
                "trusted Project run and conversation Project bindings do not match".into(),
            ));
        }
        let create_project = if action == "create" {
            if let Some(requested) = requested_project.as_deref() {
                if let Some(expected) = expected_project {
                    if requested != expected {
                        return Err(AppError::Validation(
                            "projectId does not match the trusted Project context".into(),
                        ));
                    }
                } else if !local {
                    // Not an argument the model can fix: only Main may do this.
                    return Err(AppError::Refused {
                        kind: RefusalKind::Invalid,
                        code: "main_only",
                        message: "only unbound desktop Main may select a Workflow Project; \
                                  ask the user to create this Workflow from Main"
                            .into(),
                    });
                }
                Some(requested.to_owned())
            } else {
                expected_project.map(str::to_owned)
            }
        } else {
            None
        };
        if action == "create" && create_project.is_none() {
            return Err(AppError::Validation(
                "A Workflow runs its scripts in a Project workspace; resolve the Project with the project list tool and pass its projectId.".into(),
            ));
        }
        if let Some(project) = create_project.as_deref() {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
                    .bind(project)
                    .fetch_one(self.store.pool())
                    .await?;
            if !exists {
                return Err(AppError::NotFound(format!("Project {project} not found")));
            }
        }
        if action.starts_with("template_") {
            use super::workflow_templates::WorkflowTemplateScope;
            let scope = if let Some(run) = &project_run {
                WorkflowTemplateScope::Project {
                    project_id: run.project_id.clone(),
                }
            } else if local {
                WorkflowTemplateScope::Operator
            } else {
                WorkflowTemplateScope::Conversation(conversation.to_owned())
            };
            let origin = conversation.to_owned();
            let mut context = context;
            context.conversation_id = origin;
            return self.workflow_template_tool(context, scope, args).await;
        }
        if action == "list" {
            let mut result = if let Some(run) = &project_run {
                self.project_graph_list(owner, &run.project_id, args["limit"].as_u64())
                    .await?
            } else {
                self.store
                    .graph_list(owner, if local { None } else { Some(conversation) })
                    .await
                    .map_err(store_error)?
            };
            if let Some(items) = result["items"].as_array_mut() {
                items.truncate(args["limit"].as_u64().unwrap_or(100).min(100) as usize);
            }
            return Ok(result);
        }
        let work = if action == "create" {
            use sha2::{Digest, Sha256};
            let bytes = Sha256::digest(
                format!(
                    "{owner}\0{}\0{}\0{}",
                    context.conversation_id, context.run_id, context.tool_call_id
                )
                .as_bytes(),
            );
            format!(
                "work_{}",
                uuid::Uuid::from_bytes(bytes[..16].try_into().expect("digest length"))
            )
        } else {
            args.get("workflowId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Validation("workflowId required".into()))?
                .into()
        };
        if action != "create" {
            if let Some(run) = &project_run {
                let in_project: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM work_project_context p JOIN works w ON w.work_id=p.work_id \
                     WHERE p.work_id=? AND p.project_id=? AND w.owner_id=?)",
                )
                .bind(&work)
                .bind(&run.project_id)
                .bind(owner)
                .fetch_one(self.store.pool())
                .await?;
                if !in_project {
                    return Err(AppError::NotFound("workflow not found".into()));
                }
            }
            let detail = self
                .store
                .graph_get(owner, &work)
                .await
                .map_err(store_error)?;
            if project_run.is_none()
                && !local
                && detail["conversationId"].as_str() != Some(conversation)
            {
                return Err(AppError::NotFound("workflow not found".into()));
            }
            if action == "get" {
                return Ok(detail);
            }
            if action == "delete" {
                if self.graph_ownership.is_none() {
                    return Err(AppError::Validation(
                        "Workflow dispatcher is owned by another server".into(),
                    ));
                }
                let version = args["expectedVersion"]
                    .as_u64()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| {
                        AppError::Validation("expectedVersion must be a positive integer".into())
                    })?;
                self.store
                    .graph_delete(owner, &work, version)
                    .await
                    .map_err(store_error)?;
                return Ok(
                    json!({"workflowId":work,"objective":detail["objective"],"deleted":true}),
                );
            }
            if action == "nodes" {
                return self
                    .store
                    .graph_nodes(owner, &work)
                    .await
                    .map_err(store_error);
            }
            if action == "node_attempts" {
                let node = args
                    .get("nodeId")
                    .and_then(Value::as_str)
                    .filter(|node| !node.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("nodeId required".into()))?;
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20);
                return self
                    .store
                    .graph_node_attempts(owner, &work, node, limit)
                    .await
                    .map_err(store_error);
            }
            if action == "events" {
                let after = args.get("cursor").and_then(Value::as_u64).unwrap_or(0);
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50);
                return self
                    .store
                    .graph_events(owner, &work, after, limit)
                    .await
                    .map_err(store_error);
            }
        }
        let revision_project = if action == "revise" {
            let project: Option<String> =
                sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
                    .bind(&work)
                    .fetch_optional(self.store.pool())
                    .await?
                    .flatten();
            if let Some(expected) = expected_project {
                if project.as_deref() != Some(expected) {
                    return Err(AppError::NotFound("workflow not found".into()));
                }
            }
            project
        } else {
            None
        };
        let object = args
            .as_object_mut()
            .ok_or_else(|| AppError::Validation("object required".into()))?;
        object.remove("workflowId");
        object.remove("projectId");
        object.insert(
            "commandId".into(),
            json!(format!("{}:{}", context.run_id, context.tool_call_id)),
        );
        if action == "create" {
            object.insert("expectedVersion".into(), json!(0));
        }
        let command: GraphCommand = serde_json::from_value(args)
            .map_err(|e| AppError::Validation(format!("invalid work command: {e}")))?;
        if action == "create" {
            if let Some(project) = create_project.as_deref() {
                return self
                    .create_project_graph(
                        &work,
                        &command,
                        conversation,
                        Some(&context.run_id),
                        project,
                        project_run.as_ref().map(|run| run.agent_id.as_str()),
                    )
                    .await;
            }
        }
        if let Some(graph) = command.graph.as_ref() {
            self.validate_graph_agents(graph)?;
        }
        let project = match &command.graph {
            Some(graph) => match &project_run {
                Some(run) if action == "create" => {
                    super::workflow_specs::admit_for_project(&self.specs(), &run.project_id, graph)
                        .await?
                }
                _ if action == "create" => match create_project.as_deref() {
                    Some(project) => {
                        super::workflow_specs::admit_for_project(&self.specs(), project, graph)
                            .await?
                    }
                    None => {
                        super::workflow_specs::admit(
                            self.store.pool(),
                            &self.specs(),
                            conversation,
                            graph,
                        )
                        .await?
                    }
                },
                _ => match revision_project.as_deref() {
                    Some(project) => {
                        super::workflow_specs::admit_for_project(&self.specs(), project, graph)
                            .await?
                    }
                    None => {
                        let inferred = super::workflow_specs::admit(
                            self.store.pool(),
                            &self.specs(),
                            conversation,
                            graph,
                        )
                        .await?;
                        if inferred.is_some() {
                            return Err(AppError::Validation(
                                "revising a Workflow cannot change its Project binding".into(),
                            ));
                        }
                        None
                    }
                },
            },
            None => None,
        };
        let mut result = self
            .execute_graph_command(&work, &command, Some(conversation), Some(&context.run_id))
            .await?;
        if let (Some(project), "create") = (project, action.as_str()) {
            self.record_project_work(
                &work,
                &project,
                project_run.as_ref().map(|run| run.agent_id.as_str()),
            )
            .await?;
            if let Some(object) = result.as_object_mut() {
                object.insert("projectId".into(), json!(project));
            }
        }
        Ok(result)
    }

    pub(super) async fn project_run_authority(
        &self,
        context: &WorkflowToolContext,
    ) -> Result<Option<ProjectRunAuthority>> {
        let row = sqlx::query(
            "SELECT p.project_id, p.agent_id, p.session_id AS binding_session_id, \
                    p.origin_conversation_id, r.conversation_id, r.session_id AS run_session_id, \
                    r.source, r.state AS run_state, q.run_id AS project_request_run_id \
             FROM runtime_runs r LEFT JOIN runtime_run_projects p ON p.run_id=r.id \
             LEFT JOIN project_requests q ON q.run_id=r.id WHERE r.id=?",
        )
        .bind(&context.run_id)
        .fetch_optional(self.store.pool())
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let project_id: Option<String> = row.get("project_id");
        let agent_id: Option<String> = row.get("agent_id");
        let binding_session_id: Option<String> = row.get("binding_session_id");
        let origin_conversation_id: Option<String> = row.get("origin_conversation_id");
        let source: Option<String> = row.get("source");
        let (Some(project_id), Some(agent_id), Some(origin_conversation_id)) =
            (project_id, agent_id, origin_conversation_id)
        else {
            if matches!(source.as_deref(), Some("project_pm" | "project_main")) {
                return Err(AppError::Validation(
                    "Project coordinator run has no persisted Project binding".into(),
                ));
            }
            if source.as_deref() == Some(rushdino_agent::runtime::COMMAND_TASK_SOURCE) {
                let run_conversation_id: Option<String> = row.get("conversation_id");
                if run_conversation_id.as_deref() != Some(context.conversation_id.as_str()) {
                    return Err(AppError::Validation(
                        "workflow requires the bound task conversation".into(),
                    ));
                }
                let legacy_project: Option<String> = sqlx::query_scalar(
                    "SELECT project_id FROM conversations WHERE id=? AND owner_id='local' AND kind='user'",
                )
                .bind(&context.conversation_id)
                .fetch_optional(self.store.pool())
                .await?
                .flatten();
                if legacy_project.is_none() {
                    return Err(AppError::Validation(
                        "a Project run binding is required to use Workflows from Main".into(),
                    ));
                }
            }
            return Ok(None);
        };
        let run_conversation_id: Option<String> = row.get("conversation_id");
        if source.as_deref() == Some("project_main") {
            let expected_session =
                rushdino_agent::project_requests::project_main_session_id(&project_id);
            let run_session_id: Option<String> = row.get("run_session_id");
            let run_state: String = row.get("run_state");
            let request_run_id: Option<String> = row.get("project_request_run_id");
            if agent_id != "main"
                || binding_session_id.as_deref() != Some(expected_session.as_str())
                || run_session_id.as_deref() != Some(expected_session.as_str())
                || run_conversation_id.as_deref() != Some(expected_session.as_str())
                || run_state != "running"
                || request_run_id.as_deref() != Some(context.run_id.as_str())
            {
                return Err(AppError::Validation(
                    "only an active, persisted Project Main run can use this Workflow authority"
                        .into(),
                ));
            }
            if context.conversation_id != origin_conversation_id
                && context.conversation_id != expected_session
            {
                return Err(AppError::Validation(
                    "workflow requires the bound Project Main conversation".into(),
                ));
            }
            return Ok(Some(ProjectRunAuthority {
                project_id,
                agent_id,
                origin_conversation_id,
            }));
        }
        if source.as_deref() != Some("project_pm") {
            return Err(AppError::Validation(
                "only a Project coordinator run can use this Workflow authority".into(),
            ));
        }
        if context.conversation_id != origin_conversation_id
            && run_conversation_id.as_deref() != Some(&context.conversation_id)
        {
            return Err(AppError::Validation(
                "workflow requires the bound Project run conversation".into(),
            ));
        }
        let state: Option<String> =
            sqlx::query_scalar("SELECT state FROM project_pm WHERE project_id=? AND agent_id=?")
                .bind(&project_id)
                .bind(&agent_id)
                .fetch_optional(self.store.pool())
                .await?;
        if !matches!(state.as_deref(), Some("initializing" | "ready")) {
            return Err(AppError::Validation(
                "only the assigned Project PM can use this Workflow tool".into(),
            ));
        }
        let run_state: String = row.get("run_state");
        if run_state != "running" {
            return Err(AppError::Validation(
                "only an active Project coordinator run can use this Workflow authority".into(),
            ));
        }
        Ok(Some(ProjectRunAuthority {
            project_id,
            agent_id,
            origin_conversation_id,
        }))
    }

    async fn project_graph_list(
        &self,
        owner: &str,
        project: &str,
        requested_limit: Option<u64>,
    ) -> Result<Value> {
        let limit = requested_limit.unwrap_or(100).min(100) as i64;
        let rows = sqlx::query(
            "SELECT w.work_id,w.conversation_id,w.state,w.reason,w.work_version,w.revision_id, \
             w.created_at,w.updated_at,g.graph_json FROM work_project_context p \
             JOIN works w ON w.work_id=p.work_id JOIN workflow_revisions g ON g.revision_id=w.revision_id \
             WHERE p.project_id=? AND w.owner_id=? ORDER BY w.created_at DESC,w.work_id LIMIT ?",
        )
        .bind(project)
        .bind(owner)
        .bind(limit)
        .fetch_all(self.store.pool())
        .await?;
        let items = rows
            .into_iter()
            .map(|row| {
                let graph: rushdino_common::orchestration::WorkflowGraph =
                    serde_json::from_str(&row.get::<String, _>("graph_json")).map_err(|_| {
                        AppError::Validation("stored Workflow graph is corrupt".into())
                    })?;
                Ok(json!({
                    "workflowId": row.get::<String, _>("work_id"),
                    "objective": graph.objective,
                    "state": row.get::<String, _>("state"),
                    "reason": row.get::<String, _>("reason"),
                    "workflowVersion": row.get::<i64, _>("work_version"),
                    "revisionId": row.get::<String, _>("revision_id"),
                    "conversationId": row.get::<Option<String>, _>("conversation_id"),
                    "createdAt": row.get::<String, _>("created_at"),
                    "updatedAt": row.get::<String, _>("updated_at"),
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"items": items}))
    }

    pub(super) async fn record_project_work(
        &self,
        work: &str,
        project: &str,
        agent: Option<&str>,
    ) -> Result<()> {
        let mut tx = self.store.pool().begin().await?;
        sqlx::query(
            "INSERT INTO work_project_context (work_id,project_id,agent_id) VALUES (?,?,?) \
             ON CONFLICT(work_id) DO NOTHING",
        )
        .bind(work)
        .bind(project)
        .bind(agent)
        .execute(&mut *tx)
        .await?;
        let row =
            sqlx::query("SELECT project_id,agent_id FROM work_project_context WHERE work_id=?")
                .bind(work)
                .fetch_one(&mut *tx)
                .await?;
        let bound_project: String = row.get("project_id");
        let bound_agent: Option<String> = row.get("agent_id");
        if bound_project != project || bound_agent.as_deref() != agent {
            return Err(AppError::Conflict(
                "Workflow is already bound to another Project run".into(),
            ));
        }
        sqlx::query(
            "INSERT OR IGNORE INTO project_workflows (project_id,work_id,created_at) VALUES (?,?,?)",
        )
        .bind(project)
        .bind(work)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Engaging pauses executing Workflows; releasing resumes only those it paused.
    pub(crate) async fn set_kill_switch(
        &self,
        engaged: bool,
        actor: &str,
    ) -> Result<KillSwitchChange> {
        let state = self.safety.kill_switch.set(engaged, actor).await?;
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
