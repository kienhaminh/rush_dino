use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use uuid::Uuid;

use rushdino_common::{
    models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
    timing::{self, Stage},
    AppError, Result,
};

use super::{accepts_new_work, AdmissionOrigin, RunStart};
use crate::{
    caller::{self, Caller, Turn},
    engine::{
        bootstrap::title_from, AgentEngine, AssistantRunJob, AssistantRunOutput,
        AssistantRunOverrides,
    },
    runtime::{
        AgentRuntime, AssistantRunParams, RunCounts, RunDetail, RunListFilter, RunOriginMetadata,
        RunSnapshot,
    },
};

impl AgentEngine {
    /// The harness default provider and model for an unattended run.
    pub async fn background_overrides(&self) -> AssistantRunOverrides {
        let choice = self.background.runtime().await;
        AssistantRunOverrides {
            provider: Some(choice.provider),
            provider_name: Some(choice.provider_name),
            model: Some(choice.model),
            profile_id: choice.profile_id,
            thinking_level: None,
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
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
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
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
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
            // A turn started from a Build project's fenced turn stays on its mission, and so in
            // its project folder; without the mission it would run unfenced.
            if caller.workspace_fenced {
                let mission = caller.mission_id.clone().ok_or_else(|| {
                    rushdino_common::AppError::Validation(
                        "a fenced turn without a mission cannot start another turn".into(),
                    )
                })?;
                overrides.mission_id = Some(mission);
            }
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
        let effective_oversight =
            crate::agent_manager::OversightLevel::effective(baseline_oversight, requested_oversight);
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
        let body = if crate::channel_turn::channel_of_sender(&message.from_agent).is_some() {
            crate::channel_turn::channel_turn_input(
                message.channel_card.as_deref(),
                &message.content,
            )
        } else if message.from_agent == "loop" {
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
            main_bot
                .profile_id
                .as_deref()
                .filter(|s| !s.trim().is_empty()),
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
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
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
    pub(super) async fn admit_assistant_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        overrides: AssistantRunOverrides,
        provenance: Option<(bool, Option<String>)>,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<AssistantRunOutput, String>>,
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
            let thinking_level_override = overrides.thinking_level;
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
        })
        .await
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
                "a temp-capable shell cannot block on another run".into(),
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
}
