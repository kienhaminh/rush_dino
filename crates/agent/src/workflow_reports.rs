//! Dino's short chat report when a Workflow it started finishes, fails, is
//! cancelled or pauses, so the user reads it in their language instead of a
//! fixed English template or the raw node output.
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatRequest, ThinkingLevel};
use uuid::Uuid;

const MAX_DRAFT_CHARS: usize = 6_000;
const MAX_USER_CHARS: usize = 600;

/// How a Workflow ended, or why it stopped, when Dino reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowOutcome {
    Completed,
    Failed,
    Cancelled,
    Uncertain,
    Paused,
}

impl crate::AgentEngine {
    /// A short report of a Workflow's `outcome` for the user; `draft` is the
    /// result of a completed run or what is known about any other outcome.
    pub async fn report_workflow(
        &self,
        outcome: WorkflowOutcome,
        objective: &str,
        draft: &str,
        user_text: Option<&str>,
    ) -> Result<String> {
        let response = crate::tracing::traced::chat(
            &self.provider,
            ChatRequest {
                messages: vec![Message::new(
                    Uuid::new_v4().to_string(),
                    Role::User,
                    report_prompt(outcome, objective, draft, user_text),
                )],
                tools: None,
                temperature: Some(0.3),
                max_tokens: Some(700),
                model: None,
                thinking_level: Some(ThinkingLevel::Off),
                prompt_cache_key: None,
                system_layers: None,
            },
            crate::tracing::Purpose::WorkflowReport,
            None,
        )
        .await?;
        clean_report(&response.content)
            .ok_or_else(|| AppError::Agent("workflow report response was empty".into()))
    }
}

fn report_prompt(
    outcome: WorkflowOutcome,
    objective: &str,
    draft: &str,
    user_text: Option<&str>,
) -> String {
    let (event, guidance, label) = match outcome {
        WorkflowOutcome::Completed => (
            "has just finished",
            "lead with the answer, keep only what matters (two to four sentences), and mention \
             anything the user should check or decide. When the user asked for a specific \
             deliverable, such as a list of bullets, include it itself rather than saying it \
             was written.",
            "Workflow result",
        ),
        WorkflowOutcome::Failed => (
            "did not complete successfully",
            FAILURE_GUIDANCE,
            "What is known",
        ),
        WorkflowOutcome::Cancelled => (
            "was cancelled before it finished",
            FAILURE_GUIDANCE,
            "What is known",
        ),
        WorkflowOutcome::Uncertain => (
            "stopped and its outcome could not be confirmed",
            FAILURE_GUIDANCE,
            "What is known",
        ),
        WorkflowOutcome::Paused => (
            "is paused and needs the user before it can continue",
            FAILURE_GUIDANCE,
            "What is known",
        ),
    };
    format!(
        "You are Dino, the user's assistant. A workflow you ran for the user {event}. \
         Write the chat message that reports back, the way a colleague would by message: \
         {guidance} Do not paste raw JSON, headings, links or a review summary; the user can \
         open the workflow for details. Write in the same language as the user's latest \
         message.\n\n\
         User's latest message:\n{}\n\nWorkflow goal:\n{}\n\n{label}:\n{}",
        truncate(user_text.unwrap_or("(none)").trim(), MAX_USER_CHARS),
        objective.trim(),
        truncate(draft.trim(), MAX_DRAFT_CHARS),
    )
}

const FAILURE_GUIDANCE: &str = "say plainly what happened and what the user can do next, in \
     one to three sentences. Do not invent a result or a cause that is not stated below.";

fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The model's reply without a wrapping code fence or surrounding blank space.
fn clean_report(raw: &str) -> Option<String> {
    let text = raw.trim();
    let text = match text.strip_prefix("```") {
        Some(rest) => rest
            .split_once('\n')
            .map_or("", |(_, body)| body)
            .trim_end()
            .trim_end_matches("```"),
        None => text,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
#[path = "workflow_reports_tests.rs"]
mod tests;
