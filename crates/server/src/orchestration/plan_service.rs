use super::{
    plan_store::graph::{GraphAction, GraphAdmission, GraphCommand},
    OrchestrationService,
};
use rushdino_agent::PlanToolContext;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::Weak;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KillSwitchChange {
    #[serde(flatten)]
    state: rushdino_agent::safety::KillSwitchState,
    paused_plans: Vec<String>,
    resumed_plans: Vec<String>,
}

impl OrchestrationService {
    pub(crate) async fn inspect_scheduled_plan(&self, work: &str) -> Result<Value> {
        self.store
            .graph_get(self.graph_owner()?, work)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn start_scheduled_plan(
        &self,
        template: &str,
        cron_run: &str,
        input: Option<&str>,
    ) -> Result<Value> {
        if cron_run.is_empty() || cron_run.len() > 128 || input.is_some_and(|s| s.len() > 8192) {
            return Err(AppError::Validation("invalid scheduled plan input".into()));
        }
        let digest =
            rushdino_common::orchestration::command_digest("scheduled_work", &(template, cron_run))
                .map_err(|_| AppError::Validation("invalid scheduled identity".into()))?;
        let work = format!("work_{}", &digest[..32]);
        // A cron receipt can survive a crash before recording its Plan ID. Recover
        // the admitted snapshot by deterministic identity before reading a template
        // that the operator may since have revised.
        match self.store.graph_get(self.graph_owner()?, &work).await {
            Ok(existing) => {
                self.link_scheduled(&work, template, None).await?;
                if existing["state"] != "queued"
                    || existing["reason"] != "draft"
                    || existing["planVersion"] != 1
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
            Err(super::plan_store::StoreError::NotFound) => {}
            Err(error) => return Err(store_error(error)),
        }
        let detail = self
            .inspect_scheduled_plan(template)
            .await
            .map_err(|error| match error {
                AppError::NotFound(_) => AppError::NotFound(format!(
                    "scheduled Plan template {template} no longer exists"
                )),
                other => other,
            })?;
        let mut graph: rushdino_common::orchestration::PlanGraph =
            serde_json::from_value(detail["graph"].clone())
                .map_err(|_| AppError::Validation("invalid stored graph".into()))?;
        if let Some(input) = input.filter(|s| !s.is_empty()) {
            graph.objective.push_str("\nScheduled input:\n");
            graph.objective.push_str(input);
        }
        let conversation = detail["conversationId"].as_str();
        let project = super::plan_specs::admit_scheduled(
            self.store.pool(),
            &self.specs(),
            conversation.unwrap_or_default(),
            &mut graph,
        )
        .await
        .map_err(|error| match error {
            AppError::Validation(message) => {
                AppError::Validation(format!("{message}; revise the scheduled Plan {template}"))
            }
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
                expected_version: created["planVersion"]
                    .as_u64()
                    .ok_or_else(|| AppError::Validation("missing plan version".into()))?,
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
        Ok(())
    }

    pub(crate) fn set_graph_profile(&self, profile: Option<(String, String)>) {
        *self.graph_profile.write().expect("graph profile lock") = profile;
    }

    pub(crate) fn graph_owner(&self) -> Result<&str> {
        self.operator_id.as_deref().ok_or_else(|| {
            AppError::Validation("plan requires configured operator authentication".into())
        })
    }

    pub(crate) async fn execute_graph_command(
        &self,
        work: &str,
        command: &GraphCommand,
        conversation: Option<&str>,
        source_run: Option<&str>,
    ) -> Result<Value> {
        let owner = self.graph_owner()?;
        if self.graph_ownership.is_none() {
            return Err(AppError::Validation(
                "plan dispatcher is owned by another server".into(),
            ));
        }
        let profile = self
            .graph_profile
            .read()
            .expect("graph profile lock")
            .clone();
        let admission = if command.action == GraphAction::Create {
            let (profile, model) = profile.as_ref().ok_or_else(|| {
                AppError::Provider("configure a default provider before creating a plan".into())
            })?;
            Some(GraphAdmission {
                conversation_id: conversation
                    .ok_or_else(|| AppError::Validation("source conversation required".into()))?,
                source_run_id: source_run,
                provider_profile_id: profile,
                model,
            })
        } else {
            None
        };
        let epoch = self.admission_epoch(command.action).await?;
        self.store
            .graph_command(owner, work, command, admission, epoch.as_deref())
            .await
            .map_err(store_error)
    }

    /// The Epoch a Start admits the Run with: the prompts as they are now.
    pub(crate) async fn admission_epoch(&self, action: GraphAction) -> Result<Option<String>> {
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
        Ok(Some(engine.capture_run_epoch().await?))
    }

    pub(crate) async fn graph_tool(
        &self,
        context: PlanToolContext,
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
        // The context comes from the engine task-local, never from tool arguments.
        let row = sqlx::query(
            "SELECT source FROM conversations WHERE id=? AND owner_id='local' AND kind='user'",
        )
        .bind(&context.conversation_id)
        .fetch_optional(self.store.pool())
        .await?
        .ok_or_else(|| AppError::Validation("plan requires a user conversation".into()))?;
        let source: String = row.get("source");
        let local = source == "desktop";
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action required".into()))?
            .to_owned();
        if action == "list" {
            let mut result = self
                .store
                .graph_list(
                    owner,
                    if local {
                        None
                    } else {
                        Some(&context.conversation_id)
                    },
                )
                .await
                .map_err(store_error)?;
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
            args.get("planId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Validation("planId required".into()))?
                .into()
        };
        if action != "create" {
            let detail = self
                .store
                .graph_get(owner, &work)
                .await
                .map_err(store_error)?;
            if !local && detail["conversationId"].as_str() != Some(&context.conversation_id) {
                return Err(AppError::NotFound("plan not found".into()));
            }
            if action == "get" {
                return Ok(detail);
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
        let object = args
            .as_object_mut()
            .ok_or_else(|| AppError::Validation("object required".into()))?;
        object.remove("planId");
        object.insert(
            "commandId".into(),
            json!(format!("{}:{}", context.run_id, context.tool_call_id)),
        );
        if action == "create" {
            object.insert("expectedVersion".into(), json!(0));
        }
        let command: GraphCommand = serde_json::from_value(args)
            .map_err(|e| AppError::Validation(format!("invalid work command: {e}")))?;
        let project = match &command.graph {
            Some(graph) => {
                super::plan_specs::admit(
                    self.store.pool(),
                    &self.specs(),
                    &context.conversation_id,
                    graph,
                )
                .await?
            }
            None => None,
        };
        let result = self
            .execute_graph_command(
                &work,
                &command,
                Some(&context.conversation_id),
                Some(&context.run_id),
            )
            .await?;
        if let (Some(project), "create") = (project, action.as_str()) {
            sqlx::query(
                "INSERT OR IGNORE INTO project_workflows (project_id, work_id, created_at) VALUES (?, ?, ?)",
            )
            .bind(project)
            .bind(&work)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(self.store.pool())
            .await?;
        }
        Ok(result)
    }

    /// Engaging pauses executing Plans; releasing resumes only those it paused.
    pub(crate) async fn set_kill_switch(
        &self,
        engaged: bool,
        actor: &str,
    ) -> Result<KillSwitchChange> {
        let state = self.safety.kill_switch.set(engaged, actor).await?;
        let (paused_plans, resumed_plans) = self.apply_kill_switch(engaged).await?;
        Ok(KillSwitchChange {
            state,
            paused_plans,
            resumed_plans,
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

pub(super) fn store_error(error: super::plan_store::StoreError) -> AppError {
    match error {
        super::plan_store::StoreError::NotFound => AppError::NotFound("plan not found".into()),
        super::plan_store::StoreError::Unavailable(error) => AppError::Db(Box::new(error)),
        other => AppError::Validation(other.to_string()),
    }
}

#[cfg(test)]
#[path = "plan_service_tests.rs"]
mod tests;
