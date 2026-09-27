//! Assistant runs owned by admitted command tasks.
use std::sync::Arc;

use rushdino_common::Result;

use crate::{
    engine::AssistantRunJob,
    engine_bootstrap::title_from,
    runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata, RunSnapshot},
    spend::{self, Decision, Origin},
};

impl crate::engine::AgentEngine {
    /// Writes the queued run of a task being admitted on the caller's
    /// connection, so run, task and admission commit together.
    pub async fn insert_task_run_in(
        &self,
        conn: &mut sqlx::SqliteConnection,
        run_id: &str,
        task_id: &str,
        conversation_id: &str,
        input: &str,
    ) -> Result<()> {
        AgentRuntime::insert_assistant_run_in(
            conn,
            run_id,
            AssistantRunParams {
                session_id: &format!("task-{task_id}"),
                conversation_id,
                title: title_from(input),
                input_text: input,
                provider: &self.provider_name,
                model: self.provider.model(),
                fallback_profile_id: None,
                origin: RunOriginMetadata {
                    source: Some("command_task".to_owned()),
                },
            },
        )
        .await
    }

    /// Queues a committed task run in its conversation lane; its calls are
    /// metered under the task.
    pub async fn start_task_run(
        self: &Arc<Self>,
        run_id: &str,
        task_id: &str,
        conversation_id: &str,
        input: &str,
    ) -> Result<RunSnapshot> {
        let job = AssistantRunJob {
            run_id: run_id.to_owned(),
            session_id: format!("task-{task_id}"),
            conversation_id: conversation_id.to_owned(),
            user_input: input.to_owned(),
            provider_override: None,
            provider_name: self.provider_name.clone(),
            model: self.provider.model().to_owned(),
            thinking_level_override: None,
            ws_event_tx: None,
            completion_tx: None,
            task_id: Some(task_id.to_owned()),
        };
        self.pending_assistant_runs
            .lock()
            .await
            .insert(run_id.to_owned(), job);
        let (snapshot, start_now) = self
            .runtime
            .start_admitted_run(run_id, conversation_id)
            .await?;
        if start_now {
            if let Some(job) = self.pending_assistant_runs.lock().await.remove(run_id) {
                let engine = self.clone();
                tokio::spawn(async move { engine.execute_assistant_run(job).await });
            }
        }
        Ok(snapshot)
    }

    /// The conversation's current Epoch, bound now if it has none.
    pub async fn pin_conversation_epoch(&self, conversation_id: &str) -> Result<String> {
        Ok(self.conversation_epoch(conversation_id).await?.id)
    }

    /// Whether a task in `project` may start under the global and Project caps.
    pub async fn task_spend_decision(&self, project: &str) -> Result<Decision> {
        let metering = self.spend.metering(
            spend::provider_label(&self.provider),
            self.provider.model(),
            self.provider.subscription_auth(),
        );
        self.spend
            .check_project(Origin::Task, metering, project)
            .await
    }
}
