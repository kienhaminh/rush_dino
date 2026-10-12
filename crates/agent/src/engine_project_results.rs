//! Durable Project completion input, serialized in the originating Main lane.
use std::sync::Arc;

use chrono::Utc;
use rushdino_common::Result;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    engine::AssistantRunJob,
    runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata},
};

impl crate::engine::AgentEngine {
    pub(crate) async fn dispatch_project_results(self: &Arc<Self>) -> Result<()> {
        if self.safety.kill_switch.engaged() {
            return Ok(());
        }
        let rows = sqlx::query("SELECT s.*,r.state,m.content AS delivered_content FROM project_result_synthesis s LEFT JOIN runtime_runs r ON r.id=s.synthesis_run_id LEFT JOIN project_result_messages d ON d.run_id=s.project_run_id LEFT JOIN messages m ON m.id=d.message_id WHERE (d.run_id IS NULL OR r.state NOT IN ('completed','failed','aborted')) ORDER BY s.created_at")
            .fetch_all(self.pool.as_ref()).await?;
        for row in rows {
            let project_run: String = row.get("project_run_id");
            let conversation: String = row.get("conversation_id");
            let input: String = row.get("input_text");
            let existing: Option<String> = row.get("synthesis_run_id");
            if existing.is_some()
                && row
                    .get::<Option<String>, _>("state")
                    .is_some_and(|s| matches!(s.as_str(), "failed" | "aborted"))
            {
                let content = "Main could not finish summarizing the Project result. The original report is retained in the Project run for review.";
                let message = rushdino_common::models::Message::new(
                    format!("project-result-{project_run}"),
                    rushdino_common::models::Role::Assistant,
                    content,
                );
                self.complete_conversation_turn(
                    &conversation,
                    crate::conversation_completion::TurnCompletion {
                        opening_ids: &[],
                        messages: &[message],
                        transcript: crate::conversation_completion::TranscriptPolicy::Preserve {
                            suppressed_reply: None,
                        },
                    },
                    false,
                )
                .await?;
                if let Some(run) = existing.as_deref() {
                    if let Some(trace) = self.runtime.get_run(run).await?.trace_id {
                        self.tracer
                            .link_message(
                                &trace,
                                &format!("project-result-{project_run}"),
                                &conversation,
                            )
                            .await;
                    }
                }
                let _ = self.project_requests.broadcast.send(serde_json::json!({"type":"assistant_message", "message_id":format!("project-result-{project_run}"), "run_id":existing, "conversation_id":conversation,"source":"main","content":content}));
                continue;
            }
            if let Some(run) = existing.as_deref() {
                if self.runtime.is_admitted(&conversation, run).await {
                    continue;
                }
                if let Some(content) = row.get::<Option<String>, _>("delivered_content") {
                    self.runtime.mark_completed(run, &content).await?;
                    continue;
                }
            }
            let choice = if let Some(run) = existing.as_deref() {
                let saved = self.runtime.get_run(run).await?;
                let pinned = self
                    .background
                    .choose_pinned(
                        saved.fallback_profile_id.as_deref().unwrap_or(""),
                        &saved.model,
                    )
                    .await?;
                crate::engine::AssistantRunOverrides {
                    provider: Some(pinned.provider),
                    provider_name: Some(pinned.provider_name),
                    model: Some(saved.model),
                    profile_id: saved.fallback_profile_id,
                    ..Default::default()
                }
            } else {
                self.background
                    .project_overrides(self.config.model_selection)
                    .await?
            };
            if crate::spend::precheck_with_model(
                &self.spend,
                crate::spend::Origin::Background,
                choice.provider.as_deref().unwrap_or(&self.provider),
                choice
                    .model
                    .as_deref()
                    .unwrap_or_else(|| self.provider.model()),
            )
            .await?
                == crate::spend::Decision::Deny
            {
                continue;
            }
            let run = existing.unwrap_or_else(|| Uuid::new_v4().to_string());
            let model = choice
                .model
                .as_deref()
                .unwrap_or_else(|| self.provider.model());
            let provider_name = choice
                .provider_name
                .as_deref()
                .unwrap_or(&self.provider_name);
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            if row.get::<Option<String>, _>("synthesis_run_id").is_none() {
                AgentRuntime::insert_assistant_run_in(
                    &mut tx,
                    &run,
                    AssistantRunParams {
                        selected_skills: &[],
                        session_id: &conversation,
                        conversation_id: &conversation,
                        title: "Main: synthesize Project result",
                        input_text: &input,
                        provider: provider_name,
                        model,
                        fallback_profile_id: choice.profile_id.as_deref(),
                        origin: RunOriginMetadata {
                            source: Some("project_synthesis".into()),
                        },
                        parent_session_id: None,
                        parent_run_id: Some(&project_run),
                    },
                )
                .await?;
                sqlx::query("INSERT INTO runtime_run_projects (run_id,project_id,agent_id,session_id,origin_conversation_id,root_run_id) SELECT ?,project_id,'main',?,?,root_run_id FROM runtime_run_projects WHERE run_id=?")
                    .bind(&run).bind(&conversation).bind(&conversation).bind(&project_run).execute(&mut *tx).await?;
                sqlx::query(
                    "UPDATE project_result_synthesis SET synthesis_run_id=? WHERE project_run_id=?",
                )
                .bind(&run)
                .bind(&project_run)
                .execute(&mut *tx)
                .await?;
            } else {
                // No tools are available during synthesis, so an interrupted model call is safe to retry.
                sqlx::query("UPDATE runtime_runs SET state='queued',started_at=NULL,updated_at=? WHERE id=?")
                    .bind(Utc::now().to_rfc3339()).bind(&run).execute(&mut *tx).await?;
            }
            tx.commit().await?;
            self.pending_assistant_runs
                .hold(AssistantRunJob {
                    run_id: run.clone(),
                    session_id: conversation.clone(),
                    conversation_id: conversation.clone(),
                    user_input: input,
                    provider_override: choice.provider,
                    provider_name: provider_name.to_owned(),
                    model: model.to_owned(),
                    thinking_level_override: choice.thinking_level,
                    ws_event_tx: None,
                    completion_tx: None,
                    task_id: None,
                })
                .await;
            let (_, start_now) = self.runtime.start_admitted_run(&run, &conversation).await?;
            if start_now {
                self.launch_held_run(&run).await;
            }
        }
        Ok(())
    }
}
