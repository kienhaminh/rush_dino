use super::{
    work_store::graph::{GraphAction, GraphAdmission, GraphCommand},
    OrchestrationService,
};
use rushdino_agent::WorkToolContext;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::{Arc, Weak};

struct GraphDispatcher {
    store: super::work_store::WorkStore,
}

impl OrchestrationService {
    pub(crate) async fn inspect_scheduled_work(&self, work: &str) -> Result<Value> {
        self.store
            .graph_get(self.graph_owner()?, work)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn start_scheduled_work(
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
        // A cron receipt can survive a crash before recording its Work ID. Recover
        // the admitted snapshot by deterministic identity before reading a template
        // that the operator may since have revised.
        match self.store.graph_get(self.graph_owner()?, &work).await {
            Ok(existing) => {
                if existing["state"] != "queued"
                    || existing["reason"] != "draft"
                    || existing["workVersion"] != 1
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
                        },
                        None,
                        None,
                    )
                    .await;
            }
            Err(super::work_store::StoreError::NotFound) => {}
            Err(error) => return Err(store_error(error)),
        }
        let detail = self.inspect_scheduled_work(template).await?;
        let mut graph: rushdino_common::orchestration::WorkflowGraph =
            serde_json::from_value(detail["graph"].clone())
                .map_err(|_| AppError::Validation("invalid stored graph".into()))?;
        if let Some(input) = input.filter(|s| !s.is_empty()) {
            graph.objective.push_str("\nScheduled input:\n");
            graph.objective.push_str(input);
        }
        let created = self
            .execute_graph_command(
                &work,
                &GraphCommand {
                    action: GraphAction::Create,
                    command_id: format!("cron-{cron_run}-create"),
                    expected_version: 0,
                    graph: Some(graph),
                },
                detail["conversationId"].as_str(),
                Some(cron_run),
            )
            .await?;
        self.execute_graph_command(
            &work,
            &GraphCommand {
                action: GraphAction::Start,
                command_id: format!("cron-{cron_run}-start"),
                expected_version: created["workVersion"]
                    .as_u64()
                    .ok_or_else(|| AppError::Validation("missing workflow version".into()))?,
                graph: None,
            },
            None,
            None,
        )
        .await
    }
    pub(crate) fn set_graph_profile(&self, profile: Option<(String, String)>) {
        *self.graph_profile.write().expect("graph profile lock") = profile;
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
        let owner = self.graph_owner()?;
        if self.graph_ownership.is_none() {
            return Err(AppError::Validation(
                "workflow dispatcher is owned by another server".into(),
            ));
        }
        let profile = self
            .graph_profile
            .read()
            .expect("graph profile lock")
            .clone();
        let admission = if command.action == GraphAction::Create {
            let (profile, model) = profile.as_ref().ok_or_else(|| {
                AppError::Provider("configure a default provider before creating a workflow".into())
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
        self.store
            .graph_command(owner, work, command, admission)
            .await
            .map_err(store_error)
    }

    pub(crate) async fn graph_tool(
        &self,
        context: WorkToolContext,
        mut args: Value,
    ) -> Result<Value> {
        let owner = self.graph_owner()?;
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
        .ok_or_else(|| AppError::Validation("workflow requires a user conversation".into()))?;
        let source: String = row.get("source");
        let local = matches!(source.as_str(), "desktop" | "mobile");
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
            args.get("workId")
                .and_then(Value::as_str)
                .ok_or_else(|| AppError::Validation("workId required".into()))?
                .into()
        };
        if action != "create" {
            let detail = self
                .store
                .graph_get(owner, &work)
                .await
                .map_err(store_error)?;
            if !local && detail["conversationId"].as_str() != Some(&context.conversation_id) {
                return Err(AppError::NotFound("workflow not found".into()));
            }
            if action == "get" {
                return Ok(detail);
            }
        }
        let object = args
            .as_object_mut()
            .ok_or_else(|| AppError::Validation("object required".into()))?;
        object.remove("workId");
        object.insert(
            "commandId".into(),
            json!(format!("{}:{}", context.run_id, context.tool_call_id)),
        );
        if action == "create" {
            object.insert("expectedVersion".into(), json!(0));
        }
        let command: GraphCommand = serde_json::from_value(args)
            .map_err(|e| AppError::Validation(format!("invalid work command: {e}")))?;
        self.execute_graph_command(
            &work,
            &command,
            Some(&context.conversation_id),
            Some(&context.run_id),
        )
        .await
    }

    pub(crate) async fn start_graph_dispatch(
        self: &Arc<Self>,
        runtime: Weak<crate::runtime_state::RuntimeState>,
        gateway: rushdino_gateway::GatewayControl,
        broadcast: tokio::sync::broadcast::Sender<Value>,
    ) -> Result<()> {
        if self.graph_ownership.is_none() {
            return Ok(());
        }
        self.store.graph_recover().await.map_err(store_error)?;
        // Graph tasks must not retain the process-pilot dispatcher lock after the
        // application drops. Retain only their own graph authority while active.
        let ownership = Arc::downgrade(self.graph_ownership.as_ref().expect("ownership checked"));
        let service = Arc::new(GraphDispatcher {
            store: self.store.clone(),
        });
        let gateway = gateway.downgrade();
        tokio::spawn(async move {
            let semaphore = Arc::new(tokio::sync::Semaphore::new(4));
            loop {
                if runtime.strong_count() == 0 {
                    break;
                }
                let Some(dispatch_guard) = ownership.upgrade() else {
                    break;
                };
                if let Err(error) = service.store.graph_expire().await {
                    tracing::warn!("workflow deadline enforcement: {error}");
                }
                match service.store.graph_publish().await {
                    Ok(frames) => {
                        for frame in frames {
                            let _ = broadcast.send(frame);
                        }
                    }
                    Err(error) => tracing::warn!("workflow transcript delivery: {error}"),
                }
                match service.store.graph_claim_delivery().await {
                    Ok(Some(delivery)) => {
                        let service = service.clone();
                        let gateway = gateway.clone();
                        let delivery_guard = dispatch_guard.clone();
                        tokio::spawn(async move {
                            let _ownership = delivery_guard;
                            let Some(gateway) = gateway.upgrade() else {
                                if let Err(error) = service
                                    .store
                                    .graph_retry_delivery(
                                        delivery["messageId"].as_str().unwrap_or_default(),
                                        "gateway stopped before delivery began",
                                    )
                                    .await
                                {
                                    tracing::warn!("workflow deferred delivery: {error}");
                                }
                                return;
                            };
                            let result = tokio::time::timeout(
                                std::time::Duration::from_secs(30),
                                gateway.deliver_workflow(
                                    delivery["channel"].as_str().unwrap_or_default(),
                                    delivery["recipient"].as_str().unwrap_or_default(),
                                    rushdino_gateway::DeliveryContext {
                                        run_id: delivery["workId"]
                                            .as_str()
                                            .unwrap_or_default()
                                            .into(),
                                        message_id: delivery["messageId"]
                                            .as_str()
                                            .map(str::to_owned),
                                        conversation_id: delivery["conversationId"]
                                            .as_str()
                                            .map(str::to_owned),
                                        source: delivery["channel"]
                                            .as_str()
                                            .unwrap_or_default()
                                            .into(),
                                        external_thread_id: delivery["threadId"]
                                            .as_str()
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_owned),
                                    },
                                    rushdino_gateway::rich_message::markdown_message(
                                        delivery["content"].as_str().unwrap_or_default(),
                                    ),
                                ),
                            )
                            .await;
                            if let Ok(Err(AppError::DeliveryUnavailable(error))) = &result {
                                if let Err(error) = service
                                    .store
                                    .graph_retry_delivery(
                                        delivery["messageId"].as_str().unwrap_or_default(),
                                        error,
                                    )
                                    .await
                                {
                                    tracing::warn!("workflow deferred delivery: {error}");
                                }
                                return;
                            }
                            let error = match result {
                                Ok(Ok(_)) => None,
                                Ok(Err(error)) => Some(error.to_string()),
                                Err(_) => Some("delivery acknowledgement timed out".into()),
                            };
                            if let Err(error) = service
                                .store
                                .graph_finish_delivery(
                                    delivery["messageId"].as_str().unwrap_or_default(),
                                    error.as_deref(),
                                )
                                .await
                            {
                                tracing::warn!("workflow delivery settlement: {error}");
                            }
                        });
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!("workflow outbox: {error}"),
                }
                let Some(runtime) = runtime.upgrade() else {
                    break;
                };
                let Some(engine) = runtime.engine_opt() else {
                    drop(runtime);
                    drop(dispatch_guard);
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    continue;
                };
                let profile = runtime.status().effective_profile_id;
                drop(runtime);
                let Ok(permit) = semaphore.clone().try_acquire_owned() else {
                    drop(dispatch_guard);
                    drop(engine);
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                };
                match service.store.graph_claim().await {
                    Ok(Some(launch)) => {
                        let service = service.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let _ownership = dispatch_guard;
                            if profile.as_deref() != Some(&launch.provider_profile_id)
                                || engine.workflow_model() != launch.model
                            {
                                if let Err(error) = service
                                    .store
                                    .graph_no_launch(&launch, "pinned_provider_unavailable")
                                    .await
                                {
                                    tracing::error!("workflow no-launch settlement: {error}");
                                }
                                return;
                            }
                            let request = match engine.prepare_work_node(
                                &launch.node,
                                &launch.objective,
                                &launch.criteria,
                                &launch.inputs,
                            ) {
                                Ok(request) => request,
                                Err(error) => {
                                    if let Err(error) = service
                                        .store
                                        .graph_no_launch(&launch, &error.to_string())
                                        .await
                                    {
                                        tracing::error!("workflow preflight settlement: {error}");
                                    }
                                    return;
                                }
                            };
                            let (result, uncertain) = {
                                match tokio::time::timeout(std::time::Duration::from_secs(launch.node.timeout_seconds),engine.execute_prepared_work_node(request)).await {
                                    Ok(Ok(value))=>(Ok(value),false),
                                    Ok(Err(error))=>(Err(error.to_string()),true),
                                    Err(_)=>(Err("provider deadline exceeded; request outcome is unknown".into()),true)
                                }
                            };
                            if let Err(error) =
                                service.store.graph_finish(&launch, result, uncertain).await
                            {
                                tracing::error!(work_id=%launch.work_id,"workflow result commit failed: {error}");
                            }
                        });
                    }
                    Ok(None) => {
                        drop(permit);
                        drop(dispatch_guard);
                        drop(engine);
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                    Err(error) => {
                        drop(permit);
                        drop(dispatch_guard);
                        drop(engine);
                        tracing::warn!("workflow scheduler: {error}");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        });
        Ok(())
    }
}

pub(super) fn store_error(error: super::work_store::StoreError) -> AppError {
    match error {
        super::work_store::StoreError::NotFound => AppError::NotFound("workflow not found".into()),
        _ => AppError::Validation(error.to_string()),
    }
}

#[cfg(test)]
#[path = "graph_service_tests.rs"]
mod tests;
