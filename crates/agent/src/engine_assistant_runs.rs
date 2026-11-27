//! Assistant run submission, execution, and runtime event forwarding.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, Mutex};

use rushdino_common::{
    models::{Message, Role, DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
    timing::{self, Stage},
    AppError, Result,
};
use rushdino_providers::{types::ChatResponse, Provider};
use uuid::Uuid;

use crate::{
    caller::{self, Caller, Turn},
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{
        persist_usage_metric_from_execution, AgentConfig, AssistantRunJob, AssistantRunOverrides,
    },
    engine_bootstrap::{title_from, user_message},
    react_loop::{run_react_loop, StreamingEvent},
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
    background: Option<crate::background_scope::BackgroundKind>,
    turn: Turn,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RecoveryMetadata {
    messages: Vec<Message>,
    user_msg_id: String,
    turn: Turn,
    session_id: String,
    conversation_id: String,
    user_input: String,
    provider_name: String,
    model: String,
    thinking_level: Option<rushdino_providers::types::ThinkingLevel>,
    permission_task: Option<String>,
    #[serde(default)]
    permission_verified: bool,
    #[serde(default)]
    mission_id: Option<String>,
}

struct PendingMainRecovery {
    kind: crate::run_recovery::RecoveryKind,
    summary: String,
    failed_run_id: String,
    session_id: String,
    conversation_id: String,
    original_user_input: String,
    provider_override: Option<Arc<Provider>>,
    provider_name: String,
    model: String,
    thinking_level_override: Option<rushdino_providers::types::ThinkingLevel>,
    permission_policy: crate::caller::PermissionPolicy,
    permission_task: Option<String>,
    mission_id: Option<String>,
    oversight: Option<crate::agent_manager::OversightLevel>,
    next_attempt: u8,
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
                model_selection: None,
                permission_policy: crate::caller::PermissionPolicy::Standard,
                permission_task: metadata.permission_task,
                permission_verified: metadata.permission_verified,
                mission_id: metadata.mission_id,
                oversight: None,
                recovery_attempt: 0,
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

    /// The harness default provider and model for an unattended run.
    pub async fn background_overrides(&self) -> AssistantRunOverrides {
        let choice = self.background.runtime().await;
        AssistantRunOverrides {
            provider: Some(choice.provider),
            provider_name: Some(choice.provider_name),
            model: Some(choice.model),
            profile_id: choice.profile_id,
            thinking_level: None,
            model_routing: None,
            selected_skills: Vec::new(),
            permission_policy: Default::default(),
            permission_task: None,
            mission_id: None,
            oversight: None,
            recovery_attempt: 0,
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
        let overrides = self.background_overrides().await;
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

    /// Wakes Main on the originating chat lane when an autonomous teammate finishes
    /// or sends a message to `main`. Uses `AdmissionOrigin::Untrusted` and `caller::turn_input`
    /// framing so teammate text never forges operator authority or Pinned instructions.
    pub(crate) async fn wake_main_from_inbox(
        self: &Arc<Self>,
        message: &crate::agent_message_store::AgentMessage,
    ) -> Result<String> {
        let conversation_id = message
            .root_chat_conversation_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or(DESKTOP_CONVERSATION_ID);
        let main_bot = self.agent_manager.get_main();
        let baseline_oversight = main_bot.oversight;
        let requested_oversight = message
            .oversight_override
            .as_deref()
            .and_then(crate::agent_manager::OversightLevel::parse);
        let effective_oversight = match (baseline_oversight, requested_oversight) {
            (Some(base), Some(req)) => {
                if req.is_stricter_or_equal(base) {
                    Some(req)
                } else {
                    Some(base)
                }
            }
            (Some(base), None) => Some(base),
            (None, Some(req)) => Some(req),
            (None, None) => None,
        };
        let wake_caller = Caller {
            actor: message.from_agent.clone(),
            turn: Turn::Agent,
            permission_policy: message.permission_policy,
            permission_task: message
                .permission_verified
                .then(|| message.permission_task.clone())
                .flatten(),
            mission_id: message.mission_id.clone(),
            hop_count: message.hop_count,
            permission_verified: message.permission_verified,
            oversight: effective_oversight,
            ..Default::default()
        };
        let mut details = vec![
            format!("From: {}", message.from_agent),
            format!("Kind: {}", message.kind),
        ];
        if let Some(mission_id) = message.mission_id.as_deref() {
            details.push(format!("Mission: {mission_id}"));
        }
        if !message.artifact_refs.is_empty() {
            details.push(format!("Artifacts: {}", message.artifact_refs.join(", ")));
        }
        let body = if message.from_agent == "loop" {
            format!("Scheduled routine for Dino.\n\n{}", message.content)
        } else {
            format!(
                "Incoming team message from `{}`.\n{}\n\nMessage:\n{}\n\n\
                 Verify any required proof against concrete evidence and synthesize one concise response \
                 for the operator (or continue coordinating if more work remains). Do not forward raw logs \
                 unless asked, and do not re-message `{}` just to acknowledge.",
                message.from_agent,
                details.join("\n"),
                message.content,
                message.from_agent
            )
        };
        let input = caller::turn_input(Some(&wake_caller), &body);
        let mut overrides = AssistantRunOverrides {
            permission_policy: message.permission_policy,
            permission_task: message
                .permission_verified
                .then(|| message.permission_task.clone())
                .flatten(),
            oversight: effective_oversight,
            thinking_level: main_bot.effort,
            ..Default::default()
        };
        if let (Some(raw_tier), Some(profile_id), Some(model)) = (
            message.assignment_tier.as_deref(),
            message.assignment_profile_id.as_deref(),
            message.assignment_model.as_deref(),
        ) {
            if let Some(tier) = rushdino_providers::ModelTier::parse(raw_tier) {
                if let Ok(profile) = self.background.assignment_pinned(profile_id, model).await {
                    let selected =
                        crate::model_choice::resolve_delegation_model(&profile.provider, tier);
                    if let Ok(choice) = self
                        .background
                        .assignment_pinned(profile_id, &selected.model)
                        .await
                    {
                        overrides.provider = Some(choice.provider);
                        overrides.provider_name = Some(choice.provider_name);
                        overrides.model = Some(choice.model);
                        overrides.profile_id = Some(profile_id.to_owned());
                    }
                }
            }
        } else if let (Some(profile_id), Some(model)) = (
            message.assignment_profile_id.as_deref(),
            message.assignment_model.as_deref(),
        ) {
            if let Ok(choice) = self.background.assignment_pinned(profile_id, model).await {
                overrides.provider = Some(choice.provider);
                overrides.provider_name = Some(choice.provider_name);
                overrides.model = Some(choice.model);
                overrides.profile_id = Some(profile_id.to_owned());
            }
        } else if let (Some(profile_id), Some(model)) = (
            main_bot.profile_id.as_deref().filter(|s| !s.trim().is_empty()),
            main_bot.model.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            if let Ok(choice) = self.background.assignment_pinned(profile_id, model).await {
                overrides.provider = Some(choice.provider);
                overrides.provider_name = Some(choice.provider_name);
                overrides.model = Some(choice.model);
                overrides.profile_id = Some(profile_id.to_owned());
            }
        }
        let (_snapshot, rx) = self
            .admit_assistant_run(
                conversation_id,
                conversation_id,
                &input,
                AdmissionOrigin::Untrusted,
                overrides,
                Some((message.permission_verified, message.mission_id.clone())),
            )
            .await?;
        match rx.await {
            Ok(Ok(out)) => Ok(out.response.content),
            Ok(Err(err)) => Err(AppError::Agent(err)),
            Err(_) => Err(AppError::Agent(
                "main inbox wake run exited before delivering a response".to_owned(),
            )),
        }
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
        self.admit_assistant_run(
            session_id,
            conversation_id,
            user_input,
            origin,
            overrides,
            None,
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
        provenance: Option<(bool, Option<String>)>,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        self.safety.check_spend_budget().await?;
        let (completion_tx, result_rx) = oneshot::channel();
        let (permission_verified, mission_id) = match provenance {
            Some((verified, mission)) => (verified, mission),
            None => (
                matches!(origin, AdmissionOrigin::DirectOperator),
                overrides.mission_id.clone(),
            ),
        };
        let run_id = Uuid::new_v4().to_string();
        timing::scope(&run_id, "admission", async {
        let admission = Stage::new("admission", "total");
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
        let mut thinking_level_override = overrides.thinking_level;
        let model_selection = overrides.model_routing.filter(|_| {
            matches!(origin, AdmissionOrigin::DirectOperator)
                && conversation.parent_id.is_none()
                && matches!(conversation.source.as_str(), "desktop" | "session")
                && caller::agent_turn(user_input).is_none()
        }).map(|mut policy| {
            policy.redact(&self.tracer);
            let effort = match thinking_level_override.clone().unwrap_or_else(|| self.effective_thinking_level()) {
                rushdino_providers::types::ThinkingLevel::Adaptive => rushdino_providers::types::ThinkingLevel::Medium,
                effort => effort,
            };
            thinking_level_override = Some(effort.clone());
            crate::model_routing::Selection {
                policy,
                baseline: crate::model_routing::ModelEffort { model: model.clone(), effort },
            }
        });
        let source: Option<String> = if background {
            Some("ui_action".into())
        } else if overrides.recovery_attempt > 0 {
            Some("recovery".into())
        } else {
            None
        };
        let mut tx = timing::begin(&self.pool, "admission", true).await?;
        let body = Stage::new("admission", "body");
        let reference = if matches!(origin, AdmissionOrigin::DirectOperator)
            && conversation.kind.as_str() == "user"
            && (conversation.source == "desktop" || conversation.source == "session")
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
        if let Some(selection) = &model_selection {
            sqlx::query("INSERT INTO run_model_selections (run_id, snapshot_json) VALUES (?, ?)")
                .bind(&run_id)
                .bind(serde_json::json!(selection).to_string())
                .execute(&mut *tx)
                .await?;
        }
        if let Some(reference) = reference {
            sqlx::query("UPDATE runtime_runs SET review_reference_json = ? WHERE id = ?")
                .bind(reference.to_string())
                .bind(&run_id)
                .execute(&mut *tx)
                .await?;
        }
        body.finish();
        timing::measure("admission", "commit", tx.commit()).await?;

        let (snapshot, _) = self
            .admit_held_run(AssistantRunJob {
                run_id: run_id.clone(),
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                provider_override: overrides.provider,
                provider_name,
                model,
                thinking_level_override,
                model_selection,
                permission_policy: overrides.permission_policy,
                permission_task: overrides.permission_task,
                permission_verified,
                mission_id,
                oversight: overrides.oversight,
                recovery_attempt: overrides.recovery_attempt,
                completion_tx: Some(completion_tx),
            })
            .await?;
        if let Some(trace_id) = &snapshot.trace_id {
            timing::bind_trace(trace_id);
        }
        admission.finish();
        Ok((snapshot, result_rx))
        }).await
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
            let persist_user_message = job.recovery_attempt == 0;
            let (next, pending_recovery) = timing::scope(&run_id, "execution", async {
            let execute = Stage::new("execute", "total");
            let mut pending_recovery: Option<PendingMainRecovery> = None;
            let result = Box::pin(self.execute_assistant_with_runtime(
                &run_id,
                &session_id,
                &conversation_id,
                &user_input,
                provider_override.clone(),
                &job.provider_name,
                &model,
                thinking_level_override.clone(),
                job.permission_policy,
                job.permission_task.clone(),
                job.permission_verified,
                job.mission_id.clone(),
                job.oversight,
                job.model_selection.as_ref(),
                true,
                persist_user_message,
            ))
            .await;
            execute.finish();
            let finalize = Stage::new("finalize", "total");
            let completion_tx = job.completion_tx.take();

            match result {
                Ok(response) => {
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
                        let aborted = snapshot.state == crate::runtime::RunState::Aborted
                            || snapshot.abort_requested;
                        let conv_source: Option<String> =
                            sqlx::query_scalar("SELECT source FROM conversations WHERE id = ?")
                                .bind(&conversation_id)
                                .fetch_optional(self.pool.as_ref())
                                .await
                                .ok()
                                .flatten();
                        let is_background = snapshot.source.as_deref() == Some("ui_action");
                        match crate::run_recovery::classify_main_failure(
                            &err,
                            aborted,
                            job.recovery_attempt,
                            self.config.auto_recovery,
                            conv_source.as_deref().unwrap_or(""),
                            is_background,
                        ) {
                            crate::run_recovery::RecoveryDecision::WakeMain { kind, summary } => {
                                pending_recovery = Some(PendingMainRecovery {
                                    kind,
                                    summary,
                                    failed_run_id: run_id.clone(),
                                    session_id: session_id.clone(),
                                    conversation_id: conversation_id.clone(),
                                    original_user_input: user_input.clone(),
                                    provider_override: provider_override.clone(),
                                    provider_name: job.provider_name.clone(),
                                    model: model.clone(),
                                    thinking_level_override: thinking_level_override.clone(),
                                    permission_policy: job.permission_policy,
                                    permission_task: job.permission_task.clone(),
                                    mission_id: job.mission_id.clone(),
                                    oversight: job.oversight,
                                    next_attempt: job.recovery_attempt.saturating_add(1),
                                });
                            }
                            crate::run_recovery::RecoveryDecision::Skip => {
                                if job.recovery_attempt > 0
                                    && !aborted
                                    && !is_background
                                    && matches!(
                                        conv_source.as_deref(),
                                        Some("desktop" | "session")
                                    )
                                {
                                    let notice = crate::run_recovery::fallback_recovery_notice(
                                        &crate::run_recovery::humanize_error_summary(&err),
                                    );
                                    self.publish_recovery_notice(&conversation_id, &run_id, &notice)
                                        .await;
                                }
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

            finalize.finish();
            let next = timing::measure("lane_release", "total", self.runtime.finish_assistant_run(&run_id)).await;
            (next, pending_recovery)
            }).await;
            match next {
                Ok(None) => {
                    if let Some(recovery) = pending_recovery {
                        let engine = self.clone();
                        tokio::spawn(async move {
                            if recovery.kind == crate::run_recovery::RecoveryKind::TransientProvider
                            {
                                tokio::time::sleep(crate::run_recovery::transient_retry_delay())
                                    .await;
                            }
                            engine.wake_main_for_recovery(recovery).await;
                        });
                    }
                    return;
                }
                Ok(Some(next_run_id)) => match self
                    .pending_assistant_runs
                    .next_job(&self.runtime, Some(next_run_id))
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

    async fn publish_recovery_notice(&self, conversation_id: &str, run_id: &str, text: &str) {
        let id = format!("recovery:{run_id}:{}", Uuid::new_v4());
        if let Err(error) = sqlx::query(
            "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
             SELECT ?,?,?,'progress',?,? WHERE EXISTS(SELECT 1 FROM conversations WHERE id=?)",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(run_id)
        .bind(text)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(conversation_id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::warn!(
                run_id = %run_id,
                conversation_id = %conversation_id,
                %error,
                "failed to publish fallback recovery notice"
            );
        }
    }

    fn wake_main_for_recovery(
        self: &Arc<Self>,
        recovery: PendingMainRecovery,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>> {
        let engine = self.clone();
        Box::pin(async move {
            let recovery_caller = Caller {
                actor: "recovery".to_owned(),
                turn: Turn::Agent,
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                permission_verified: false,
                mission_id: recovery.mission_id.clone(),
                oversight: recovery.oversight,
                ..Default::default()
            };
            let prompt = crate::run_recovery::build_main_recovery_prompt(
                recovery.kind,
                &recovery.failed_run_id,
                &recovery.original_user_input,
                &recovery.summary,
            );
            let input = caller::turn_input(Some(&recovery_caller), &prompt);
            let overrides = AssistantRunOverrides {
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                oversight: recovery.oversight,
                provider: recovery.provider_override.clone(),
                provider_name: Some(recovery.provider_name.clone()),
                model: Some(recovery.model.clone()),
                thinking_level: recovery.thinking_level_override.clone(),
                recovery_attempt: recovery.next_attempt,
                ..Default::default()
            };
            if let Err(error) = engine
                .admit_assistant_run(
                    &recovery.session_id,
                    &recovery.conversation_id,
                    &input,
                    AdmissionOrigin::Untrusted,
                    overrides,
                    Some((false, recovery.mission_id.clone())),
                )
                .await
            {
                tracing::warn!(
                    failed_run_id = %recovery.failed_run_id,
                    conversation_id = %recovery.conversation_id,
                    %error,
                    "failed to admit recovery run"
                );
                let notice = crate::run_recovery::fallback_recovery_notice(&recovery.summary);
                engine
                    .publish_recovery_notice(
                        &recovery.conversation_id,
                        &recovery.failed_run_id,
                        &notice,
                    )
                    .await;
            }
        })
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
        permission_verified: bool,
        mission_id: Option<String>,
        oversight_override: Option<crate::agent_manager::OversightLevel>,
        model_selection: Option<&crate::model_routing::Selection>,
        recoverable: bool,
        persist_user_message: bool,
    ) -> Result<ChatResponse> {
        let selected = if let Some(selection) = model_selection {
            Some(
                self.select_run_model(run_id, conversation_id, user_input, selection)
                    .await?,
            )
        } else {
            None
        };
        let model = selected.as_ref().map_or(model, |plan| plan.model.as_str());
        let thinking_level_override = selected
            .as_ref()
            .map(|plan| plan.effort.clone())
            .or(thinking_level_override);
        let setup = Stage::new("prepare", "setup");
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
        timing::bind_trace(&turn_trace_id);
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
        setup.finish();
        let prepare = Stage::new("prepare", "context");
        let (prepared, recovered_verified, recovered_mission) =
            if let Some(checkpoint) = &recovered_checkpoint {
                let metadata: RecoveryMetadata =
                    serde_json::from_value(checkpoint.get("engine").cloned().unwrap_or_default())
                        .map_err(|error| {
                        rushdino_common::AppError::Agent(format!(
                            "invalid approval recovery: {error}"
                        ))
                    })?;
                (
                    Ok(PreparedTurn {
                        messages: metadata.messages,
                        user_msg_id: metadata.user_msg_id,
                        background: None,
                        turn: metadata.turn,
                    }),
                    metadata.permission_verified,
                    metadata.mission_id,
                )
            } else {
                let prepared = crate::tracing::scope::within(Some(&trace), async {
                    let selected_skills = self.runtime.get_selected_skills(run_id).await?;
                    self.prepare_assistant_turn(
                        run_id,
                        conversation_id,
                        user_input,
                        provider_name,
                        model,
                        model_selection.is_some(),
                        &selected_skills,
                        persist_user_message,
                    )
                    .await
                })
                .await;
                (prepared, permission_verified, mission_id)
            };
        let permission_verified = recovered_verified;
        let mission_id = recovered_mission;
        prepare.finish();
        let PreparedTurn {
            messages,
            user_msg_id,
            background,
            turn,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                return Err(err);
            }
        };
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
                turn,
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                provider_name: provider_name.to_owned(),
                model: model.to_owned(),
                thinking_level: thinking_level_override.clone(),
                permission_task: permission_task.clone(),
                permission_verified,
                mission_id: mission_id.clone(),
            };
            Some(serde_json::json!({"engine": metadata, "run_id": run_id}))
        } else {
            None
        };
        let opening_ids = history_ids(&messages);

        let (internal_tx, internal_rx) = mpsc::channel(128);
        let runtime = self.runtime.clone();
        let run_id = run_id.to_owned();
        let conversation_id = conversation_id.to_owned();
        let run_id_for_events = run_id.clone();
        let forwarder = tokio::spawn(async move {
            forward_runtime_events(runtime, run_id_for_events, internal_rx).await;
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
            mission_id: mission_id.or_else(|| Some(run_id.clone())),
            hop_count: 0,
            permission_verified,
            oversight: oversight_override.or_else(|| self.agent_manager.get_main().oversight),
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
        let result = timing::measure("model_loop", "total", model_call).await;

        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        if persist_user_message {
            self.tracer
                .link_message(&trace.trace_id, &user_msg_id, &conversation_id)
                .await;
        }
        let (response, all_messages, _timing) = result?;
        let _ = timing::measure("events", "drain", forwarder).await;
        let completion = Stage::new("completion", "total");
        let stored = self
            .conversation
            .complete_turn(
                &conversation_id,
                TurnCompletion {
                    notification_run: Some(&run_id),
                    run_output: Some(&response.content),
                    opening_ids: &opening_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve,
                },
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
        completion.finish();
        trace.finish_ok(Some(&response.content));
        Ok(response)
    }

    #[allow(clippy::too_many_arguments)]
    async fn prepare_assistant_turn(
        &self,
        run_id: &str,
        conversation_id: &str,
        user_input: &str,
        provider_name: &str,
        model: &str,
        preserve_context: bool,
        selected_skills: &[crate::skill_manager::LoadedSkill],
        persist_user_message: bool,
    ) -> Result<PreparedTurn> {
        let background = self.background_kind(conversation_id).await?;
        let mut messages = self
            .conversation
            .context_messages_with_policy(
                conversation_id,
                &format!("{provider_name}/{model}"),
                preserve_context,
            )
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

        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await?;
        let system_message = self
            .build_conversation_system_prompt(
                conversation_id,
                selected_skills,
                background.clone(),
                source.as_deref(),
            )
            .await?;
        messages.insert(0, system_message);
        // Main only in the operator's own chats: a background session only reads (ADR 0064, 0013).
        let turn = match source.as_deref() {
            _ if background.is_some() => Turn::Background,
            Some("background") => Turn::Background,
            Some(_) => Turn::Main,
            _ => Turn::Agent,
        };

        let speaks_for_user = caller::agent_turn(user_input).is_none();
        let mut user_msg = user_message(user_input);
        let admitted_at = self.runtime.get_run(run_id).await?.created_at;
        user_msg.created_at = chrono::DateTime::parse_from_rfc3339(&admitted_at)
            .map_err(|error| AppError::Agent(format!("invalid run admission time: {error}")))?
            .with_timezone(&chrono::Utc);
        if persist_user_message {
            self.save_user_message_with_follow_up(
                conversation_id,
                &user_msg,
                user_input,
                background.is_none() && speaks_for_user,
            )
            .await?;
        } else {
            user_msg.is_ephemeral = Some(true);
        }
        let user_msg_id = user_msg.id.clone();
        // Memory loads passively: at most a pointer at the tail of the context,
        // just before the user's message, so the agent notices it and searches itself
        // (ADR 0051).
        messages.extend(self.recall_hint_message(user_input).await);
        messages.push(user_msg);
        Ok(PreparedTurn {
            messages,
            user_msg_id,
            background,
            turn,
        })
    }
}

pub(crate) fn history_ids(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role != Role::System && m.is_ephemeral != Some(true))
        .map(|m| m.id.clone())
        .collect()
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

pub(crate) async fn forward_runtime_events(
    runtime: Arc<AgentRuntime>,
    run_id: String,
    mut internal_rx: mpsc::Receiver<StreamingEvent>,
) {
    while let Some(event) = internal_rx.recv().await {
        match event {
            StreamingEvent::ToolStart { tool_name, .. } => {
                let _ = runtime
                    .mark_tool_started(
                        &run_id,
                        &tool_name,
                        Some(format!("Tool `{tool_name}` started execution.")),
                    )
                    .await;
            }
            StreamingEvent::ToolEnd {
                tool_name,
                is_error,
                ..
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
            }
        }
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
