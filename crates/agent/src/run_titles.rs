//! A few words on what a finished assistant run did, shown in activity lists.
//! Titles are written on request, so runs nobody looks at cost no model call.
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};
use uuid::Uuid;

const MAX_TITLE_CHARS: usize = 60;
const MAX_INPUT_CHARS: usize = 800;
const MAX_REPLY_CHARS: usize = 1_200;

impl crate::AgentEngine {
    /// The run's stored title, written first if the completed run has none.
    pub async fn summarize_run(&self, run_id: &str) -> Result<String> {
        let run = self.runtime.get_run(run_id).await?;
        if let Some(summary) = run.summary {
            return Ok(summary);
        }
        let (crate::runtime::RunState::Completed, Some(input), Some(reply)) =
            (run.state, run.input_text, run.output_text)
        else {
            return Err(AppError::Conflict(format!(
                "run {run_id} has not completed with a reply"
            )));
        };
        let title = title_run(&self.provider, &input, &reply).await?;
        self.runtime.set_summary(run_id, &title).await?;
        Ok(title)
    }
}

/// Asks the model for a short title of the request and Dino's reply.
async fn title_run(provider: &Provider, input: &str, reply: &str) -> Result<String> {
    let response = crate::tracing::traced::chat(
        provider,
        ChatRequest {
            messages: vec![Message::new(
                Uuid::new_v4().to_string(),
                Role::User,
                title_prompt(input, reply),
            )],
            tools: None,
            temperature: Some(0.2),
            max_tokens: Some(64),
            model: None,
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
            mcp_bridge: None,
            cli_sandbox: Default::default(),
        },
        crate::tracing::Purpose::RunTitle,
        None,
    )
    .await?;
    clean_title(&response.content)
        .ok_or_else(|| AppError::Agent("run title response was empty".into()))
}

fn title_prompt(input: &str, reply: &str) -> String {
    format!(
        "Write a title of at most six words for what the assistant did in this exchange, \
         like \"Check Vietjet fares\" or \"Unlink folder from Sanity Demo\". Write it in the \
         same language as the request. Reply with the title only.\n\n\
         Request:\n{}\n\nAssistant reply:\n{}",
        truncate(input.trim(), MAX_INPUT_CHARS),
        truncate(reply.trim(), MAX_REPLY_CHARS),
    )
}

fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The model's first line without labels, quotes or a closing period.
fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line);
    let line = line
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '*' | '`'))
        .trim_end_matches('.')
        .trim();
    (!line.is_empty()).then(|| truncate(line, MAX_TITLE_CHARS))
}

#[cfg(test)]
#[path = "run_titles_tests.rs"]
mod tests;
