//! Assistant run submission, execution, and runtime event forwarding.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{mpsc, Mutex};

use rushdino_common::models::{Message, Role};
#[cfg(test)]
use rushdino_common::Result;
use rushdino_providers::Provider;

#[cfg(test)]
use crate::runtime::RunSnapshot;
use crate::{
    engine::{live_stream::LiveStreamBus, AgentEngine, AssistantRunJob},
    react_loop::StreamingEvent,
    runtime::AgentRuntime,
};

mod admission;
pub use admission::AtomicRunAdmission;
mod execution;
mod prepare;
mod recovery;
mod run_turn;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionOrigin {
    DirectOperator,
    Untrusted,
    TelegramCardSelection,
    /// A gateway receipt. Keep its anchor with the queued job until its lane is ready.
    ChannelMessage(uuid::Uuid),
    Background,
    Routine(bool),
}

/// Assistant runs queued in a conversation lane and not yet executing, by run ID. The
/// runtime keeps one for every engine built on it: a rebuilt engine shares the old one's
/// lanes, so the engine that moves a lane on must find a run the other one admitted.
#[derive(Default)]
pub(crate) struct PendingAssistantRuns(Mutex<HashMap<String, HeldRun>>);

/// A queued run's job and the engine that admitted it, which runs it with the provider and
/// tools it was admitted under. Tests hold jobs without an engine.
pub(crate) struct HeldRun {
    pub(crate) job: AssistantRunJob,
    pub(crate) engine: Option<Arc<AgentEngine>>,
}

impl PendingAssistantRuns {
    pub(crate) async fn hold(&self, job: AssistantRunJob, engine: Option<Arc<AgentEngine>>) {
        self.0
            .lock()
            .await
            .insert(job.run_id.clone(), HeldRun { job, engine });
    }

    pub(crate) async fn take(&self, run_id: &str) -> Option<AssistantRunJob> {
        self.take_held(run_id).await.map(|held| held.job)
    }

    async fn take_held(&self, run_id: &str) -> Option<HeldRun> {
        self.0.lock().await.remove(run_id)
    }

    /// Holds `job` before its run enters the lane, so whoever moves the lane
    /// to it, or a reset that takes it out of the queue, finds the job; the
    /// job is taken back if the run is not admitted.
    #[cfg(test)]
    pub(crate) async fn admit(
        &self,
        runtime: &AgentRuntime,
        job: AssistantRunJob,
    ) -> Result<(RunSnapshot, bool)> {
        let run_id = job.run_id.clone();
        let conversation_id = job.conversation_id.clone();
        self.hold(job, None).await;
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

    /// The held run the lane moved to. A run without a held job has no
    /// worker to end it, so it is failed and the lane moves past it.
    pub(crate) async fn next_job(
        &self,
        runtime: &AgentRuntime,
        mut next_run_id: Option<String>,
    ) -> Option<HeldRun> {
        while let Some(run_id) = next_run_id {
            if let Some(held) = self.take_held(&run_id).await {
                return Some(held);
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
    pub overrides: super::AssistantRunOverrides,
}

pub(super) struct PreparedTurn {
    pub(super) messages: Vec<Message>,
    pub(super) opening_ids: Vec<String>,
    pub(super) user_msg_id: String,
    pub(super) session_ctx: Arc<crate::tool_registry::SessionToolContext>,
    pub(super) project_folder: Option<std::path::PathBuf>,
    pub(super) turn: crate::caller::Turn,
    pub(super) desktop_turn: bool,
    pub(super) operator_chat_id: Option<String>,
}

pub(super) struct PendingMainRecovery {
    pub(super) kind: crate::run_recovery::RecoveryKind,
    pub(super) summary: String,
    pub(super) failed_run_id: String,
    pub(super) session_id: String,
    pub(super) conversation_id: String,
    pub(super) original_user_input: String,
    pub(super) provider_override: Option<Arc<Provider>>,
    pub(super) provider_name: String,
    pub(super) model: String,
    pub(super) thinking_level_override: Option<rushdino_providers::types::ThinkingLevel>,
    pub(super) mission_id: Option<String>,
    pub(super) next_attempt: u8,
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
    internal_rx: mpsc::Receiver<StreamingEvent>,
) {
    forward_runtime_events_with_live_stream(runtime, run_id, None, None, internal_rx).await;
}

pub(crate) async fn forward_runtime_events_with_live_stream(
    runtime: Arc<AgentRuntime>,
    run_id: String,
    conversation_id: Option<String>,
    live_stream: Option<Arc<LiveStreamBus>>,
    mut internal_rx: mpsc::Receiver<StreamingEvent>,
) {
    while let Some(event) = internal_rx.recv().await {
        match event {
            StreamingEvent::TextDelta { text } => {
                if let (Some(cid), Some(bus)) = (conversation_id.as_deref(), live_stream.as_ref()) {
                    bus.publish_text(cid, &run_id, &text);
                }
            }
            StreamingEvent::ThinkingDelta { thinking } => {
                if let (Some(cid), Some(bus)) = (conversation_id.as_deref(), live_stream.as_ref()) {
                    bus.publish_thinking(cid, &run_id, &thinking);
                }
            }
            StreamingEvent::DraftReset => {
                if let (Some(cid), Some(bus)) = (conversation_id.as_deref(), live_stream.as_ref()) {
                    bus.reset(cid, &run_id);
                }
            }
            StreamingEvent::ToolStart { tool_name, .. } => {
                if let (Some(cid), Some(bus)) = (conversation_id.as_deref(), live_stream.as_ref()) {
                    bus.reset(cid, &run_id);
                }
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
pub(super) fn accepts_new_work(
    source: &str,
    conversation_id: &str,
    session_id: &str,
    background: bool,
) -> bool {
    !(source == "desktop_peer"
        || (source == rushdino_common::models::TELEGRAM_DM_SOURCE
            && !crate::operator_chat::is_dm(crate::agent_manager::MAIN_BOT_ID, conversation_id))
        || (source == "background" && !background)
        || (background && (source != "background" || conversation_id != session_id))
        || (source == "desktop"
            && conversation_id != rushdino_common::models::DESKTOP_CONVERSATION_ID))
}

#[cfg(test)]
#[path = "assistant_runs_tests.rs"]
mod tests;
