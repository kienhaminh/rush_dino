//! Assistant run submission, execution, and runtime event forwarding.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot, Mutex};

use rushdino_common::{
    models::{Message, Role, DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};
use rushdino_providers::{types::ChatResponse, Provider};
use uuid::Uuid;

use crate::{
    caller::{self, Caller, Turn},
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{
        persist_usage_metric_from_execution, AgentConfig, AssistantRunJob, AssistantRunOverrides,
        WsStreamEvent,
    },
    engine_bootstrap::{title_from, user_message},
    react_loop::{run_react_loop, run_react_loop_streaming, StreamingEvent},
    runtime::{
        AgentRuntime, AssistantRunParams, RunCounts, RunDetail, RunListFilter, RunOriginMetadata,
        RunSnapshot,
    },
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

#[derive(Clone, Copy)]
enum AdmissionOrigin {
    DirectOperator,
    Untrusted,
    Background,
}

/// Assistant runs queued in a conversation lane and not yet executing, by run ID.
#[derive(Default)]
pub(crate) struct PendingAssistantRuns(Mutex<HashMap<String, AssistantRunJob>>);

impl PendingAssistantRuns {
    pub(crate) async fn hold(&self, job: AssistantRunJob) {
        self.0.lock().await.insert(job.run_id.clone(), job);
    }

    pub(crate) async fn take(&self, run_id: &str) -> Option<AssistantRunJob> {
        self.0.lock().await.remove(run_id)
    }

    /// Holds `job` before its run enters the lane, so whoever moves the lane
    /// to it, or a reset that takes it out of the queue, finds the job; the
    /// job is taken back if the run is not admitted.
    pub(crate) async fn admit(
        &self,
        runtime: &AgentRuntime,
        job: AssistantRunJob,
    ) -> Result<(RunSnapshot, bool)> {
        let run_id = job.run_id.clone();
        let conversation_id = job.conversation_id.clone();
        self.hold(job).await;
        let admitted = runtime.start_admitted_run(&run_id, &conversation_id).await;
        if admitted.is_err() {
            self.take(&run_id).await;
        }
        admitted
    }

    /// Drops the jobs of runs a session reset took out of the queue and tells
    /// their waiters.
    pub(crate) async fn clear(&self, run_ids: &[String]) {
        for run_id in run_ids {
            if let Some(job) = self.take(run_id).await {
                if let Some(tx) = job.completion_tx {
                    let _ = tx.send(Err("run cleared by a session reset".to_owned()));
                }
            }
        }
    }

    /// The job of the run the lane moved to. A run without a held job has no
    /// worker to end it, so it is failed and the lane moves past it.
    pub(crate) async fn next_job(
        &self,
        runtime: &AgentRuntime,
        mut next_run_id: Option<String>,
    ) -> Option<AssistantRunJob> {
        while let Some(run_id) = next_run_id {
            if let Some(job) = self.take(&run_id).await {
                return Some(job);
            }
            tracing::error!(run_id = %run_id, "lane moved to a run with no held job");
            if let Err(error) = runtime
                .mark_failed(&run_id, "The run lost its worker before it started.")
                .await
            {
                tracing::warn!(run_id = %run_id, %error, "failed to fail a run with no held job");
            }
            next_run_id = match runtime.finish_assistant_run(&run_id).await {
                Ok(next) => next,
                Err(error) => {
                    tracing::error!(run_id = %run_id, %error, "failed to advance session lane");
                    None
                }
            };
        }
        None
    }
}

enum RunReply {
    Completion(oneshot::Sender<std::result::Result<crate::engine::AssistantRunOutput, String>>),
    Stream(mpsc::Sender<WsStreamEvent>),
}

/// A turn `start_run` starts.
pub struct RunStart<'a> {
    pub session_id: &'a str,
    pub conversation_id: &'a str,
    pub message: &'a str,
    pub overrides: AssistantRunOverrides,
}

struct PreparedTurn {
    messages: Vec<Message>,
    user_msg_id: String,
    epoch_id: Option<String>,
    background: Option<crate::background_scope::BackgroundKind>,
    turn: Turn,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RecoveryMetadata {
    messages: Vec<Message>,
    user_msg_id: String,
    epoch_id: Option<String>,
    turn: Turn,
    session_id: String,
    conversation_id: String,
    user_input: String,
    provider_name: String,
    model: String,
    thinking_level: Option<rushdino_providers::types::ThinkingLevel>,
    permission_task: Option<String>,
}

impl crate::engine::AgentEngine {
    async fn fail_saved_approval(
        &self,
        root: &str,
        checkpoint: &serde_json::Value,
        reason: &str,
    ) -> Result<()> {
        let mut frames = vec![checkpoint];
        let mut ids = std::collections::HashSet::from([root]);
        while let Some(frame) = frames.pop() {
            if let Some(id) = frame["metadata"]["child_run_id"].as_str() {
                ids.insert(id);
            }
            if let Some(children) = frame["react"]["children"].as_object() {
                frames.extend(children.values());
            }
        }
        for id in ids {
            if let Ok(run) = self.runtime.get_run(id).await {
                if !matches!(
                    run.state,
                    crate::runtime::RunState::Completed
                        | crate::runtime::RunState::Failed
                        | crate::runtime::RunState::Aborted
                ) {
                    self.runtime.mark_failed(id, reason).await?;
                }
            }
        }
        Ok(())
    }

    pub async fn recover_shell_approvals(
        self: &Arc<Self>,
        mut providers: HashMap<String, std::result::Result<Arc<Provider>, String>>,
    ) -> Result<()> {
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        for (run_id, mut checkpoint, _) in store.resumable().await? {
            if let Ok(approvals) = store.open_approvals(&run_id).await {
                crate::approval_checkpoint::stamp_approvals(&mut checkpoint, &approvals);
            }
            let recovered = serde_json::from_value::<RecoveryMetadata>(
                checkpoint.get("engine").cloned().unwrap_or_default(),
            );
            let metadata = match recovered {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Invalid saved approval context: {error}"),
                    )
                    .await?;
                    continue;
                }
            };
            let provider_override = match providers.remove(&run_id) {
                Some(Ok(provider)) if provider.model() == metadata.model => Some(provider),
                None if metadata.provider_name == self.provider_name
                    && metadata.model == self.provider.model() =>
                {
                    None
                }
                failure => {
                    let reason = match failure {
                        Some(Err(error)) => error,
                        _ => "original provider and model are unavailable".into(),
                    };
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Approval recovery: {reason}"),
                    )
                    .await?;
                    continue;
                }
            };
            let job = AssistantRunJob {
                run_id: run_id.clone(),
                session_id: metadata.session_id,
                conversation_id: metadata.conversation_id,
                user_input: metadata.user_input,
                provider_override,
                provider_name: metadata.provider_name,
                model: metadata.model,
                thinking_level_override: metadata.thinking_level,
                permission_policy: crate::caller::PermissionPolicy::Standard,
                permission_task: metadata.permission_task,
                ws_event_tx: None,
                completion_tx: None,
            };
            if let Err(error) = self.admit_held_run(job).await {
                tracing::error!(%run_id, %error, "failed to recover approval run");
                self.fail_saved_approval(&run_id, &checkpoint, &error.to_string())
                    .await?;
            }
        }
        Ok(())
    }

    /// The provider, model and effort for an unattended run on `input`.
    pub async fn background_overrides(&self, _input: &str) -> AssistantRunOverrides {
        let choice = self.background.runtime().await;
        AssistantRunOverrides {
            model_selection: Some(rushdino_common::config::ModelSelection::Manual),
            provider: Some(choice.provider),
            provider_name: Some(choice.provider_name),
            model: Some(choice.model),
            profile_id: choice.profile_id,
            thinking_level: choice.effort,
            selected_skills: Vec::new(),
            permission_policy: Default::default(),
            permission_task: None,
        }
    }

    pub(crate) async fn submit_background_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        let overrides = self.background_overrides(user_input).await;
        self.submit_http_run_selected(
            session_id,
            conversation_id,
            user_input,
            AdmissionOrigin::Background,
            overrides,
        )
        .await
    }

    pub async fn submit_http_run_with_overrides(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        mut overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        overrides.permission_task = Some(user_input.to_owned());
        self.submit_http_run_selected(
            session_id,
            conversation_id,
            user_input,
            AdmissionOrigin::DirectOperator,
            overrides,
        )
        .await
    }

    /// Starts a turn in the conversation's lane, retaining the caller's authority.
    pub async fn start_run(
        self: &Arc<Self>,
        caller: Option<&Caller>,
        start: RunStart<'_>,
    ) -> Result<RunSnapshot> {
        let RunStart {
            session_id,
            conversation_id,
            message,
            mut overrides,
        } = start;
        if let Some(caller) = caller {
            overrides.permission_policy = caller.permission_policy;
            overrides.permission_task = caller.permission_task.clone();
        } else {
            overrides.permission_task = Some(message.to_owned());
        }
        self.conversation
            .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, conversation_id)
            .await?;
        caller::may_start_turn(caller)?;
        let input = caller::turn_input(caller, message);
        self.submit_http_run_selected(
            session_id,
            conversation_id,
            &input,
            if caller.is_none() {
                AdmissionOrigin::DirectOperator
            } else {
                AdmissionOrigin::Untrusted
            },
            overrides,
        )
        .await
        .map(|(run, _)| run)
    }

    async fn submit_http_run_selected(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        let (result_tx, result_rx) = oneshot::channel();
        let snapshot = self
            .admit_assistant_run(
                session_id,
                conversation_id,
                user_input,
                origin,
                overrides,
                RunReply::Completion(result_tx),
            )
            .await?;
        Ok((snapshot, result_rx))
    }

    pub async fn submit_ws_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        mut overrides: AssistantRunOverrides,
        event_tx: mpsc::Sender<WsStreamEvent>,
    ) -> Result<RunSnapshot> {
        overrides.permission_task = Some(user_input.to_owned());
        self.admit_assistant_run(
            session_id,
            conversation_id,
            user_input,
            AdmissionOrigin::DirectOperator,
            overrides,
            RunReply::Stream(event_tx),
        )
        .await
    }

    /// Checks the conversation accepts new work, picks the model, queues the
    /// run in its conversation lane and starts it when the lane is free.
    async fn admit_assistant_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        overrides: AssistantRunOverrides,
        reply: RunReply,
    ) -> Result<RunSnapshot> {
        let background = matches!(origin, AdmissionOrigin::Background);
        let conversation = self
            .conversation
            .get_owned_conversation("local", conversation_id)
            .await?;
        if !accepts_new_work(
            &conversation.source,
            &conversation.id,
            session_id,
            background,
        ) {
            return Err(rushdino_common::AppError::Validation(
                "Historical chats are read-only; send work through Main".into(),
            ));
        }
        let provider = overrides.provider.as_ref().unwrap_or(&self.provider);
        let provider_name = overrides
            .provider_name
            .clone()
            .unwrap_or_else(|| self.provider_name.clone());
        let selected_model = overrides
            .model
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let model = selected_model;
        let thinking_level_override = overrides.thinking_level;
        let run_id = Uuid::new_v4().to_string();
        let source: Option<String> = background.then(|| "ui_action".into());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let reference = if matches!(origin, AdmissionOrigin::DirectOperator)
            && conversation.kind.as_str() == "user"
            && (conversation.source == "desktop" || conversation.source == "mobile")
            && conversation.parent_id.is_none()
            && caller::agent_turn(user_input).is_none()
        {
            let reference = crate::approval_reference::capture(&mut tx, conversation_id).await?;
            let unchanged = crate::tracing::redact::json_strings_unchanged(&reference, &|text| {
                let (safe, truncated) = self.tracer.redact_with_limit(text, 9000);
                !truncated && safe == text
            });
            Some(if !unchanged {
                serde_json::json!({"status":"unavailable", "reference_only":true, "reason":"redacted_context"})
            } else {
                reference
            })
        } else {
            None
        };
        AgentRuntime::insert_assistant_run_in(
            &mut tx,
            &run_id,
            AssistantRunParams {
                session_id,
                conversation_id,
                title: if background {
                    &conversation.title
                } else {
                    title_from(
                        caller::agent_turn(user_input).map_or(user_input, |(_, words)| words),
                    )
                },
                input_text: user_input,
                provider: &provider_name,
                model: &model,
                fallback_profile_id: overrides.profile_id.as_deref(),
                origin: RunOriginMetadata {
                    source: source.clone(),
                },
                parent_session_id: conversation.parent_id.as_deref(),
                parent_run_id: None,
                selected_skills: &overrides.selected_skills,
            },
        )
        .await?;
        if let Some(reference) = reference {
            sqlx::query("UPDATE runtime_runs SET review_reference_json = ? WHERE id = ?")
                .bind(reference.to_string())
                .bind(&run_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        let (ws_event_tx, completion_tx) = match reply {
            RunReply::Completion(tx) => (None, Some(tx)),
            RunReply::Stream(tx) => (Some(tx), None),
        };
        let (snapshot, _) = self
            .admit_held_run(AssistantRunJob {
                run_id,
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                provider_override: overrides.provider,
                provider_name,
                model,
                thinking_level_override,
                permission_policy: overrides.permission_policy,
                permission_task: overrides.permission_task,
                ws_event_tx,
                completion_tx,
            })
            .await?;
        Ok(snapshot)
    }

    /// Admits `job`'s run (see `PendingAssistantRuns::admit`) and spawns it
    /// if it starts now.
    pub(crate) async fn admit_held_run(
        self: &Arc<Self>,
        job: AssistantRunJob,
    ) -> Result<(RunSnapshot, bool)> {
        let run_id = job.run_id.clone();
        let (snapshot, start_now) = self
            .pending_assistant_runs
            .admit(&self.runtime, job)
            .await?;
        if start_now {
            self.launch_held_run(&run_id).await;
        }
        Ok((snapshot, start_now))
    }

    /// Spawns a held run; a run its lane has already taken is left alone.
    pub(crate) async fn launch_held_run(self: &Arc<Self>, run_id: &str) {
        if let Some(job) = self.pending_assistant_runs.take(run_id).await {
            let engine = self.clone();
            tokio::spawn(async move { engine.execute_assistant_run(job).await });
        }
    }

    /// The runs `filter` wants of the sessions `caller` reads (`caller::SessionReach`), as
    /// `ensure_sees_run` decides for one run.
    pub async fn list_runs(
        &self,
        mut filter: RunListFilter,
        caller: Option<&Caller>,
    ) -> Result<Vec<RunSnapshot>> {
        filter.reach = Some(caller::SessionReach::of(caller));
        self.runtime.list_runs(filter).await
    }

    /// A run with its latest events; a run `caller` does not see is not found.
    pub async fn get_run_detail(
        &self,
        run_id: &str,
        event_limit: i64,
        caller: Option<&Caller>,
    ) -> Result<RunDetail> {
        self.ensure_sees_run(run_id, caller).await?;
        self.runtime.get_run_detail(run_id, event_limit).await
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunSnapshot> {
        self.runtime.get_run(run_id).await
    }

    /// Waits for a run to change or finish; a run `caller` does not see is not found.
    pub async fn wait_for_run(
        &self,
        run_id: &str,
        timeout: Duration,
        require_terminal: bool,
        caller: Option<&Caller>,
    ) -> Result<RunSnapshot> {
        self.ensure_sees_run(run_id, caller).await?;
        if !timeout.is_zero()
            && caller.is_some_and(|caller| {
                !caller.workspace_only
                    || caller.workspace.as_ref().is_none_or(|workspace| {
                        crate::seatbelt::writes_temp(&[std::path::PathBuf::from(workspace)])
                    })
            })
            && !self.runtime.get_run(run_id).await?.state.is_terminal()
        {
            return Err(AppError::Validation(
                "a temp-capable shell cannot block on another run; use one literal `rushdino run wait --id <id>` tool call, not a shell wrapper or polling loop".into(),
            ));
        }
        self.runtime
            .wait_for_run(run_id, timeout, require_terminal)
            .await
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<RunSnapshot> {
        let outcome = self.runtime.abort_run(run_id).await?;
        if outcome.removed_from_queue {
            if let Some(job) = self.pending_assistant_runs.take(run_id).await {
                if let Some(tx) = job.completion_tx {
                    let _ = tx.send(Err("run aborted before execution started".to_owned()));
                }
            }
        }
        Ok(outcome.snapshot)
    }

    pub async fn list_session_runs(
        &self,
        conversation_id: &str,
        limit: i64,
    ) -> Result<Vec<RunSnapshot>> {
        self.runtime.list_session_runs(conversation_id, limit).await
    }

    pub async fn run_counts(&self) -> Result<RunCounts> {
        self.runtime.counts().await
    }

    pub(crate) async fn execute_assistant_run(self: Arc<Self>, mut job: AssistantRunJob) {
        loop {
            let run_id = job.run_id.clone();
            let session_id = job.session_id.clone();
            let conversation_id = job.conversation_id.clone();
            let user_input = job.user_input.clone();
            let provider_override = job.provider_override.clone();
            let model = job.model.clone();
            let thinking_level_override = job.thinking_level_override.clone();
            let ws_event_tx = job.ws_event_tx.clone();
            let result = Box::pin(self.execute_assistant_with_runtime(
                &run_id,
                &session_id,
                &conversation_id,
                &user_input,
                provider_override,
                &job.provider_name,
                &model,
                thinking_level_override,
                job.permission_policy,
                job.permission_task.clone(),
                true,
                ws_event_tx.clone(),
            ))
            .await;
            let completion_tx = job.completion_tx.take();

            match result {
                Ok((response, reply_id)) => {
                    match self
                        .runtime
                        .mark_completed(&run_id, &response.content)
                        .await
                    {
                        // A failed finalization (a reset may have deleted the
                        // run) still releases the lane below.
                        Err(err) => {
                            tracing::error!(run_id = %run_id, error = %err, "failed to finalize completed run");
                            if let Some(tx) = completion_tx {
                                let _ = tx.send(Err(err.to_string()));
                            }
                        }
                        Ok(snapshot) => {
                            let _ = crate::approval_checkpoint::ApprovalCheckpointStore::new(
                                self.pool.clone(),
                            )
                            .delete_chain(&run_id)
                            .await;
                            if snapshot.state == crate::runtime::RunState::Completed {
                                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                                    let _ = ws_event_tx
                                        .send(WsStreamEvent::AssistantMessage {
                                            run_id: run_id.clone(),
                                            conversation_id: conversation_id.clone(),
                                            message_id: reply_id,
                                            content: response.content.clone(),
                                            rich_content: response.rich_content.clone(),
                                        })
                                        .await;
                                }
                            }
                            if let Some(tx) = completion_tx {
                                let _ = tx.send(
                                    if snapshot.state == crate::runtime::RunState::Completed {
                                        Ok(crate::engine::AssistantRunOutput { response })
                                    } else {
                                        Err(snapshot
                                            .policy
                                            .reason
                                            .clone()
                                            .unwrap_or_else(|| "run aborted".to_owned()))
                                    },
                                );
                            }
                        }
                    }
                }
                Err(err) => match self.runtime.mark_failed(&run_id, &err.to_string()).await {
                    Err(persist_err) => {
                        tracing::error!(
                            run_id = %run_id,
                            error = %persist_err,
                            "failed to persist failed run state"
                        );
                        if let Some(tx) = completion_tx {
                            let _ = tx.send(Err(err.to_string()));
                        }
                    }
                    Ok(snapshot) => {
                        let _ = crate::approval_checkpoint::ApprovalCheckpointStore::new(
                            self.pool.clone(),
                        )
                        .delete_chain(&run_id)
                        .await;
                        if snapshot.state != crate::runtime::RunState::Aborted {
                            if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                                let _ = ws_event_tx
                                    .send(WsStreamEvent::Error {
                                        run_id: run_id.clone(),
                                        conversation_id: conversation_id.clone(),
                                        message: err.to_string(),
                                    })
                                    .await;
                            }
                        }

                        if let Some(tx) = completion_tx {
                            let message = if snapshot.state == crate::runtime::RunState::Aborted {
                                snapshot
                                    .policy
                                    .reason
                                    .clone()
                                    .unwrap_or_else(|| "run aborted".to_owned())
                            } else {
                                snapshot.error.clone().unwrap_or_else(|| err.to_string())
                            };
                            let _ = tx.send(Err(message));
                        }
                    }
                },
            }

            match self.runtime.finish_assistant_run(&run_id).await {
                Ok(next_run_id) => match self
                    .pending_assistant_runs
                    .next_job(&self.runtime, next_run_id)
                    .await
                {
                    Some(next_job) => job = next_job,
                    None => return,
                },
                Err(err) => {
                    tracing::error!(run_id = %run_id, error = %err, "failed to advance session lane");
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_assistant_with_runtime(
        &self,
        run_id: &str,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        provider_override: Option<Arc<Provider>>,
        provider_name: &str,
        model: &str,
        thinking_level_override: Option<rushdino_providers::types::ThinkingLevel>,
        permission_policy: crate::caller::PermissionPolicy,
        permission_task: Option<String>,
        recoverable: bool,
        ws_event_tx: Option<mpsc::Sender<WsStreamEvent>>,
    ) -> Result<(ChatResponse, Option<String>)> {
        let provider = provider_override.unwrap_or_else(|| self.provider.clone());
        let identity = crate::tracing::ModelIdentity {
            provider: provider_name.to_owned(),
            model: model.to_owned(),
            auth_method: match provider.kind_and_auth().1 {
                rushdino_common::config::AuthMethod::ApiKey => "apikey",
                rushdino_common::config::AuthMethod::OAuth => "oauth",
            }
            .to_owned(),
        };
        let turn_trace_id = self
            .runtime
            .get_run(run_id)
            .await
            .ok()
            .and_then(|snapshot| snapshot.trace_id)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let trace = crate::tracing::TraceContext::new(
            self.tracer.clone(),
            turn_trace_id,
            Some(conversation_id.to_owned()),
            identity.provider.clone(),
            identity.model.clone(),
            identity.auth_method.clone(),
            Some(user_input),
        );
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        let recovered_chain = store.chain_for_run(run_id).await?;
        let open = store.open_approvals(run_id).await?;
        let recovered_checkpoint = if let Some(mut chain) = recovered_chain {
            crate::approval_checkpoint::stamp_approvals(&mut chain, &open);
            Some(chain)
        } else {
            store
                .for_run(run_id)
                .await?
                .map(|(checkpoint, _)| checkpoint)
        };
        let prepared = if let Some(checkpoint) = &recovered_checkpoint {
            let metadata: RecoveryMetadata =
                serde_json::from_value(checkpoint.get("engine").cloned().unwrap_or_default())
                    .map_err(|error| {
                        rushdino_common::AppError::Agent(format!(
                            "invalid approval recovery: {error}"
                        ))
                    })?;
            Ok(PreparedTurn {
                messages: metadata.messages,
                user_msg_id: metadata.user_msg_id,
                epoch_id: metadata.epoch_id,
                background: None,
                turn: metadata.turn,
            })
        } else {
            crate::tracing::scope::within(Some(&trace), async {
                let selected_skills = self.runtime.get_selected_skills(run_id).await?;
                self.prepare_assistant_turn(
                    run_id,
                    conversation_id,
                    user_input,
                    provider_name,
                    model,
                    &selected_skills,
                )
                .await
            })
            .await
        };
        let PreparedTurn {
            messages,
            user_msg_id,
            epoch_id,
            background,
            turn,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                return Err(err);
            }
        };
        if let Some(epoch_id) = epoch_id.as_deref() {
            trace.bind_epoch(epoch_id);
        }
        let checkpoint = if let Some(mut checkpoint) = recovered_checkpoint {
            checkpoint["run_id"] = serde_json::json!(run_id);
            if open.len() == 1 && open[0].call_path.is_empty() {
                checkpoint["resume_request"] = serde_json::to_value(&open[0].request)
                    .map_err(|error| rushdino_common::AppError::Agent(error.to_string()))?;
            }
            Some(checkpoint)
        } else if recoverable
            && turn == Turn::Main
            && background.is_none()
            && permission_policy != crate::caller::PermissionPolicy::FullAccess
        {
            let metadata = RecoveryMetadata {
                messages: messages.clone(),
                user_msg_id: user_msg_id.clone(),
                epoch_id: epoch_id.clone(),
                turn,
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                provider_name: provider_name.to_owned(),
                model: model.to_owned(),
                thinking_level: thinking_level_override.clone(),
                permission_task: permission_task.clone(),
            };
            Some(serde_json::json!({"engine": metadata, "run_id": run_id}))
        } else {
            None
        };
        let history_ids = crate::epoch::history_ids(&messages);

        let (internal_tx, internal_rx) = mpsc::channel(128);
        let runtime = self.runtime.clone();
        let run_id = run_id.to_owned();
        let conversation_id = conversation_id.to_owned();
        let run_id_for_events = run_id.clone();
        let conversation_id_for_events = conversation_id.clone();
        let ws_event_tx_clone = ws_event_tx.clone();
        let forwarder = tokio::spawn(async move {
            forward_runtime_events(
                runtime,
                run_id_for_events,
                conversation_id_for_events,
                internal_rx,
                ws_event_tx_clone,
            )
            .await;
        });

        let tool_context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some(session_id.to_owned()),
            conversation_id: Some(conversation_id.to_owned()),
            run_id: Some(run_id.clone()),
            delegation_depth: 0,
            turn,
            permission_policy,
            permission_task,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: ws_event_tx.clone(),
        };

        let effective_config = AgentConfig {
            model_override: Some(model.to_owned()),
            thinking_level: thinking_level_override
                .unwrap_or_else(|| self.effective_thinking_level()),
            ..self.config.clone()
        };
        let (tool_registry, session_ctx) = if let Some(kind) = background {
            (
                self.tool_registry.clone(),
                Arc::new(self.background_tooling(kind)),
            )
        } else if conversation_id == DESKTOP_CONVERSATION_ID {
            (
                self.tool_registry.clone(),
                Arc::new(self.session_ctx.for_main_chat()),
            )
        } else {
            (self.tool_registry.clone(), self.main_tooling())
        };
        let model_call = crate::model_choice::with_provider(Some(provider.clone()), async {
            if ws_event_tx.is_some() {
                with_tool_execution_context(
                    tool_context,
                    Box::pin(run_react_loop_streaming(
                        provider.clone(),
                        tool_registry,
                        session_ctx,
                        messages,
                        &effective_config,
                        internal_tx,
                        Some(run_id.as_str()),
                        Some(&trace),
                    )),
                )
                .await
            } else {
                with_tool_execution_context(
                    tool_context,
                    Box::pin(run_react_loop(
                        provider,
                        tool_registry,
                        session_ctx,
                        messages,
                        &effective_config,
                        Some(internal_tx),
                        Some(run_id.as_str()),
                        Some(&trace),
                    )),
                )
                .await
            }
        });
        let model_call = async {
            let pooled = crate::approval_checkpoint::bind_pool(self.pool.clone(), async {
                crate::approval_checkpoint::flush().await?;
                model_call.await
            });
            if let Some(checkpoint) = checkpoint {
                crate::approval_checkpoint::scope(checkpoint, pooled).await
            } else {
                crate::managed_commands::scope(&run_id, self.pool.clone(), pooled).await
            }
        };
        let result = model_call.await;

        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        self.tracer
            .link_message(&trace.trace_id, &user_msg_id, &conversation_id)
            .await;
        let (response, all_messages, _timing) = result?;
        let _ = forwarder.await;
        let stored = self
            .complete_conversation_turn(
                &conversation_id,
                TurnCompletion {
                    notification_run: Some(&run_id),
                    run_output: Some(&response.content),
                    opening_ids: &history_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve,
                },
                epoch_id.is_some(),
            )
            .await;
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                trace.finish_error(Some(&error.to_string()));
                return Err(error);
            }
        };
        for message in &stored {
            self.tracer
                .link_message(&trace.trace_id, &message.id, &conversation_id)
                .await;
        }
        persist_usage_metric_from_execution(
            &self.usage_metrics,
            &conversation_id,
            &response,
            &identity,
        )
        .await;
        trace.finish_ok(Some(&response.content));
        // The reply the user reads is the turn's last saved assistant message.
        let reply_id = stored
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
            .map(|m| m.id.clone());
        Ok((response, reply_id))
    }

    /// The body of the conversation's pinned instructions when they differ from those its
    /// Epoch froze, so a pin reaches the next turn without changing the cached system prompt.
    async fn changed_pins(&self, frozen: &str) -> Option<String> {
        let current = self.pinned_section().await;
        let titled = current
            .as_deref()
            .map(crate::pinned_instructions::titled)
            .unwrap_or_default();
        match current {
            _ if titled == frozen => None,
            None => Some(
                "The user removed the pinned instructions in the system prompt; stop following them."
                    .to_owned(),
            ),
            Some(body) => Some(format!(
                "{body}\n\nThese are the current pinned instructions; they replace any in the system prompt."
            )),
        }
    }

    async fn prepare_assistant_turn(
        &self,
        run_id: &str,
        conversation_id: &str,
        user_input: &str,
        provider_name: &str,
        model: &str,
        selected_skills: &[crate::skill_manager::LoadedSkill],
    ) -> Result<PreparedTurn> {
        let background = self.background_kind(conversation_id).await?;
        let mut messages = self
            .conversation
            .context_messages(conversation_id, &format!("{provider_name}/{model}"))
            .await?;
        let steering_ids: Vec<String> =
            sqlx::query_scalar("SELECT message_id FROM run_steering WHERE run_id=?")
                .bind(run_id)
                .fetch_all(self.pool.as_ref())
                .await?;
        messages.retain(|message| !steering_ids.contains(&message.id));

        // 1 rolling breakpoint on the last persisted history message.
        if let Some(last) = messages.last_mut() {
            last.cache_breakpoint = Some(true);
        }

        let epoch = self.conversation_epoch(conversation_id).await?;
        let mut system_message = epoch.system_message();
        let frozen_pins = epoch.snapshot.layers.pinned_instructions.clone();
        let epoch_id = Some(epoch.id);
        // The surface hint stays in the cached prefix, ahead of per-run skills.
        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await?;
        if let Some(hint) = source
            .as_deref()
            .and_then(crate::reply_surface::reply_surface_hint)
        {
            push_system_layer(&mut system_message, hint.to_owned());
        }
        // Upgrade current approval guidance without rewriting the frozen Epoch or history.
        let approval_policy = crate::system_prompt::CURRENT_APPROVAL_REVIEW_POLICY;
        if !system_message.content.contains(approval_policy) {
            push_system_layer(&mut system_message, approval_policy.to_owned());
        }
        let security_mode = match self.process_launcher.guard.policy() {
            crate::caller::PermissionPolicy::Standard => "Standard",
            crate::caller::PermissionPolicy::AutoReview => "Auto Review",
            crate::caller::PermissionPolicy::FullAccess => "Full Access",
        };
        push_system_layer(&mut system_message, format!("Current system-wide shell security mode: {security_mode}. This host setting selects the approval behavior; it does not grant authority for unrelated work."));
        if let Some(prompt) = selected_skills_prompt(selected_skills) {
            push_system_layer(&mut system_message, prompt);
        }
        messages.insert(0, system_message);
        // Main only in the operator's own chats: a background session only reads (ADR 0064, 0013).
        let turn = match source.as_deref() {
            _ if background.is_some() => Turn::Background,
            Some("background") => Turn::Background,
            Some(_) => Turn::Main,
            _ => Turn::Agent,
        };

        // Changed pins reach the turn ahead of the user's message.
        if let Some(body) = self.changed_pins(&frozen_pins).await {
            let mut pins = Message::new(
                uuid::Uuid::new_v4().to_string(),
                Role::User,
                crate::pinned_instructions::titled(&body),
            );
            pins.is_ephemeral = Some(true);
            messages.push(pins);
        }

        let speaks_for_user = caller::agent_turn(user_input).is_none();
        let mut user_msg = user_message(user_input);
        let admitted_at = self.runtime.get_run(run_id).await?.created_at;
        user_msg.created_at = chrono::DateTime::parse_from_rfc3339(&admitted_at)
            .map_err(|error| AppError::Agent(format!("invalid run admission time: {error}")))?
            .with_timezone(&chrono::Utc);
        self.save_user_message_with_follow_up(
            conversation_id,
            &user_msg,
            user_input,
            background.is_none() && speaks_for_user,
        )
        .await?;
        let user_msg_id = user_msg.id.clone();
        // Memory loads passively: at most a pointer at the tail of the context,
        // just before the user's message, so the agent notices it and searches itself
        // (ADR 0051).
        messages.extend(self.recall_hint_message(user_input).await);
        messages.push(user_msg);
        Ok(PreparedTurn {
            messages,
            user_msg_id,
            epoch_id,
            background,
            turn,
        })
    }
}

fn push_system_layer(system_message: &mut Message, layer: String) {
    if let Some(layers) = system_message.system_layers.as_mut() {
        layers.push(layer);
        system_message.content = layers.join("\n\n");
    } else {
        system_message.content.push_str("\n\n");
        system_message.content.push_str(&layer);
    }
}

pub(crate) fn selected_skills_prompt(
    skills: &[crate::skill_manager::LoadedSkill],
) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut prompt = String::from(
        "## Skills selected for this run\nThese instructions apply only to this run. Selecting a skill does not grant any additional tools or permissions.\n",
    );
    for skill in skills {
        prompt.push_str(&format!(
            "\n### {}\n{}\nSource: {}\nSHA-256: {}\n\n{}\n",
            skill.name, skill.description, skill.path, skill.hash, skill.instructions
        ));
    }
    Some(prompt)
}

/// How often streamed text is saved to the run while a reply streams.
const OUTPUT_WRITE_INTERVAL: Duration = Duration::from_millis(500);

/// Decides when streamed text is saved: the first chunk at once, then at most once per
/// interval, so a reply costs a few writes instead of one transaction per chunk.
pub(crate) struct OutputThrottle {
    interval: Duration,
    last_write: Option<Instant>,
    pending: bool,
}

impl OutputThrottle {
    pub(crate) fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_write: None,
            pending: false,
        }
    }

    /// Records a chunk received at `now`; true when the text should be written now.
    pub(crate) fn push(&mut self, now: Instant) -> bool {
        self.pending = true;
        self.last_write
            .is_none_or(|last| now.duration_since(last) >= self.interval)
    }

    pub(crate) fn written(&mut self, now: Instant) {
        self.last_write = Some(now);
        self.pending = false;
    }

    /// Text received since the last write.
    pub(crate) fn pending(&self) -> bool {
        self.pending
    }
}

pub(crate) async fn forward_runtime_events(
    runtime: Arc<AgentRuntime>,
    run_id: String,
    conversation_id: String,
    mut internal_rx: mpsc::Receiver<StreamingEvent>,
    ws_event_tx: Option<mpsc::Sender<WsStreamEvent>>,
) {
    let mut streamed_output = String::new();
    let mut throttle = OutputThrottle::new(OUTPUT_WRITE_INTERVAL);
    while let Some(event) = internal_rx.recv().await {
        if !matches!(event, StreamingEvent::ChatChunk(_)) && throttle.pending() {
            let _ = runtime.record_output_text(&run_id, &streamed_output).await;
            throttle.written(Instant::now());
        }
        match event {
            StreamingEvent::ChatChunk(chunk) => {
                let write = !chunk.delta.is_empty() && {
                    streamed_output.push_str(&chunk.delta);
                    throttle.push(Instant::now())
                };
                // The client gets the chunk before the run row is saved.
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ChatChunk {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            chunk,
                        })
                        .await;
                }
                if write {
                    let _ = runtime.record_output_text(&run_id, &streamed_output).await;
                    throttle.written(Instant::now());
                }
            }
            StreamingEvent::AssistantReset => {
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::AssistantReset {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                        })
                        .await;
                }
            }
            StreamingEvent::ToolStart {
                tool_call_id,
                tool_name,
                args,
            } => {
                let _ = runtime
                    .mark_tool_started(
                        &run_id,
                        &tool_name,
                        Some(format!("Tool `{tool_name}` started execution.")),
                    )
                    .await;
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ToolStart {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            tool_call_id,
                            tool_name,
                            args,
                        })
                        .await;
                }
            }
            StreamingEvent::ToolEnd {
                tool_call_id,
                tool_name,
                result,
                is_error,
            } => {
                let _ = runtime
                    .mark_tool_finished(
                        &run_id,
                        &tool_name,
                        is_error,
                        if is_error {
                            format!("Tool `{tool_name}` returned an error.")
                        } else {
                            format!("Tool `{tool_name}` completed.")
                        },
                    )
                    .await;
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ToolEnd {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            tool_call_id,
                            tool_name,
                            result,
                            is_error,
                        })
                        .await;
                }
            }
        }
    }
    if throttle.pending() {
        let _ = runtime.record_output_text(&run_id, &streamed_output).await;
    }
}

/// Whether a conversation takes a new Run.
fn accepts_new_work(
    source: &str,
    conversation_id: &str,
    session_id: &str,
    background: bool,
) -> bool {
    !((source == "background" && !background)
        || (background && (source != "background" || conversation_id != session_id))
        || (source == "desktop"
            && conversation_id != rushdino_common::models::DESKTOP_CONVERSATION_ID))
}

#[cfg(test)]
#[path = "engine_assistant_runs_tests.rs"]
mod tests;
