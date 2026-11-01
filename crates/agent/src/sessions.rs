//! Sessions as people and agents list them: summaries with status, context use and Project
//! layer (ADR 0049), filtered by Project and by what the calling agent may see.
use chrono::{DateTime, Duration, Utc};
use rushdino_common::{AppError, Result};
use rushdino_providers::catalog::context_budget;
use serde::{Deserialize, Serialize};

use crate::{
    caller::{self, Caller},
    epoch::EpochStatus,
    runtime::{RunSnapshot, RunState},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextWindowSummary {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub limit_tokens: Option<u32>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub usage_ratio: Option<f64>,
    pub measured_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
    pub status: String,
    pub message_count: usize,
    pub last_role: Option<String>,
    pub last_message_preview: Option<String>,
    pub active_run_count: usize,
    pub queued_run_count: usize,
    pub last_run_id: Option<String>,
    pub context_window: SessionContextWindowSummary,
    /// `project` for a session of a Project, `global` for a general one (ADR 0049).
    pub layer: &'static str,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    pub session: SessionSummary,
    pub messages: Vec<rushdino_common::models::Message>,
    #[serde(flatten)]
    pub epoch: EpochStatus,
}

/// Which sessions a listing wants: one Project's, only general ones, or all.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct SessionFilter {
    pub project: Option<String>,
    #[serde(default)]
    pub global: bool,
}

impl SessionFilter {
    /// Whether a session of `project` is listed for `caller`.
    pub fn admits(&self, project: Option<&str>, caller: Option<&Caller>) -> bool {
        let wanted = match (&self.project, self.global) {
            (_, true) => project.is_none(),
            (Some(wanted), false) => project == Some(wanted.as_str()),
            (None, false) => true,
        };
        wanted && caller::sees_session(caller, project)
    }
}

/// What a session is doing, from its newest runs.
pub fn session_status(
    archived: bool,
    runs: &[RunState],
    updated_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> &'static str {
    let any = |state: RunState| runs.contains(&state);
    if archived {
        "archived"
    } else if any(RunState::AwaitingInput) {
        "awaiting_input"
    } else if any(RunState::Blocked) {
        "blocked"
    } else if active_runs(runs) > 0 || now - updated_at <= Duration::minutes(30) {
        "active"
    } else {
        "idle"
    }
}

fn active_runs(runs: &[RunState]) -> usize {
    runs.iter()
        .filter(|state| {
            matches!(
                state,
                RunState::Running | RunState::AwaitingApproval | RunState::AwaitingInput
            )
        })
        .count()
}

fn truncate_preview(content: &str) -> String {
    let trimmed = content.trim();
    let cut = rushdino_common::text::truncate_chars(trimmed, 100);
    if cut.len() == trimmed.len() {
        return trimmed.to_owned();
    }
    format!("{cut}...")
}

impl crate::engine::AgentEngine {
    /// The user sessions `filter` wants that `caller` may see.
    pub async fn list_sessions(
        &self,
        filter: &SessionFilter,
        caller: Option<&Caller>,
    ) -> Result<Vec<SessionSummary>> {
        let conversations = self.list_conversations().await?;
        let mut items = Vec::with_capacity(conversations.len());
        for conversation in conversations {
            if filter.admits(conversation.project_id.as_deref(), caller) {
                items.push(self.session_summary(&conversation.id).await?);
            }
        }
        Ok(items)
    }

    /// Agent inbox sessions.
    pub async fn list_agent_sessions(&self) -> Result<Vec<SessionSummary>> {
        let conversations = self.list_agent_conversations().await?;
        let mut items = Vec::with_capacity(conversations.len());
        for conversation in conversations {
            items.push(self.session_summary(&conversation.id).await?);
        }
        Ok(items)
    }

    /// One session with its messages; a session `caller` may not see is not found.
    pub async fn session_detail(
        &self,
        id: &str,
        caller: Option<&Caller>,
        pending_epoch: bool,
    ) -> Result<SessionDetail> {
        let session = self.session_summary(id).await?;
        if !caller::sees_session(caller, session.project_id.as_deref()) {
            return Err(AppError::NotFound("session not found".into()));
        }
        let messages = self.get_conversation_messages(id).await?;
        let epoch = self.conversation_epoch_status(id, pending_epoch).await?;
        Ok(SessionDetail {
            session,
            messages,
            epoch,
        })
    }

    /// Clears a session's history and returns it as it now stands; a session `caller` may not
    /// see is not found.
    pub async fn reset_session_summary(
        &self,
        id: &str,
        caller: Option<&Caller>,
    ) -> Result<SessionSummary> {
        if caller.is_some() {
            let project = self.get_session_record(id).await?.conversation.project_id;
            caller::ensure_sees_session(caller, project.as_deref(), "session")?;
        }
        self.reset_session(id).await?;
        self.session_summary(id).await
    }

    /// A session's latest runs; a session `caller` may not see is not found.
    pub async fn session_runs(
        &self,
        id: &str,
        caller: Option<&Caller>,
        limit: i64,
    ) -> Result<Vec<RunSnapshot>> {
        if caller.is_some() {
            let project = self.get_session_record(id).await?.conversation.project_id;
            caller::ensure_sees_session(caller, project.as_deref(), "session")?;
        }
        self.list_session_runs(id, limit).await
    }

    /// Hides a run `caller` may not see, as not found: a run is read with its session
    /// (`caller::SessionReach`), the run's conversation or, when that is not stored, its session.
    pub async fn ensure_sees_run(&self, run_id: &str, caller: Option<&Caller>) -> Result<()> {
        let reach = caller::SessionReach::of(caller);
        if reach.all {
            return Ok(());
        }
        let run = self.get_run(run_id).await?;
        let mut project = None;
        for session in [run.conversation_id, run.session_id].into_iter().flatten() {
            if let Ok(record) = self.get_session_record(&session).await {
                project = record.conversation.project_id;
                break;
            }
        }
        if reach.admits(project.as_deref()) {
            Ok(())
        } else {
            Err(AppError::NotFound("run not found".into()))
        }
    }

    pub async fn session_summary(&self, conversation_id: &str) -> Result<SessionSummary> {
        let conversation = self.get_session_record(conversation_id).await?;
        let messages = self
            .get_conversation_messages(conversation_id)
            .await
            .unwrap_or_default();
        let runs = self
            .list_session_runs(conversation_id, 10)
            .await
            .unwrap_or_default();
        let states: Vec<RunState> = runs.iter().map(|run| run.state).collect();
        let active_run_count = active_runs(&states);
        let queued_run_count = states
            .iter()
            .filter(|state| **state == RunState::Queued)
            .count();
        let last_message = messages.last();
        let latest_run = runs.first();
        // Usage metrics are stored under the run's conversation UUID, which may differ
        // from the session ID (e.g. "main"). Fall back to the session ID if no run exists.
        let usage_conversation_id = latest_run
            .and_then(|r| r.conversation_id.as_deref())
            .unwrap_or(conversation_id);
        let latest_usage = self
            .latest_usage_metric(usage_conversation_id)
            .await
            .ok()
            .flatten();
        let model = latest_usage
            .as_ref()
            .map(|usage| usage.model.clone())
            .or_else(|| latest_run.map(|run| run.model.clone()));
        let provider = latest_usage
            .as_ref()
            .map(|usage| usage.provider.clone())
            .or_else(|| latest_run.map(|run| run.provider.clone()));
        let limit_tokens = model
            .as_deref()
            .map(|model| context_budget(model, self.config().max_context_tokens) as u32);
        let prompt_tokens = latest_usage.as_ref().map(|usage| usage.prompt_tokens);
        let completion_tokens = latest_usage.as_ref().map(|usage| usage.completion_tokens);
        let total_tokens = latest_usage.as_ref().map(|usage| usage.total_tokens);
        let usage_ratio = match (prompt_tokens, limit_tokens) {
            (Some(prompt), Some(limit)) if limit > 0 => Some(prompt as f64 / f64::from(limit)),
            _ => None,
        };
        let status = session_status(
            conversation.archived_at.is_some(),
            &states,
            conversation.conversation.updated_at,
            Utc::now(),
        );
        let project_id = conversation.conversation.project_id.clone();
        let project_name = match &project_id {
            Some(project_id) => {
                sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
                    .bind(project_id)
                    .fetch_optional(self.pool.as_ref())
                    .await?
            }
            None => None,
        };
        Ok(SessionSummary {
            layer: if project_id.is_some() {
                "project"
            } else {
                "global"
            },
            project_id,
            project_name,
            id: conversation.conversation.id,
            title: conversation.conversation.title,
            created_at: conversation.conversation.created_at.to_rfc3339(),
            updated_at: conversation.conversation.updated_at.to_rfc3339(),
            archived_at: conversation.archived_at.map(|value| value.to_rfc3339()),
            status: status.to_owned(),
            message_count: messages.len(),
            last_role: last_message.map(|message| format!("{:?}", message.role).to_lowercase()),
            last_message_preview: last_message.map(|message| truncate_preview(&message.content)),
            active_run_count,
            queued_run_count,
            last_run_id: latest_run.map(|run| run.id.clone()),
            context_window: SessionContextWindowSummary {
                provider,
                model,
                limit_tokens,
                prompt_tokens,
                completion_tokens,
                total_tokens,
                usage_ratio,
                measured_at: latest_usage.map(|usage| usage.created_at),
            },
        })
    }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;
