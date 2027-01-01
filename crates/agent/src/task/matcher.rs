//! Lightweight 1-call peer matcher selecting which idle bot should claim an open task.
use crate::provider::types::{ChatRequest, ChatResponse, ThinkingLevel};
use rushdino_common::{
    Result,
    models::{Message, Role},
};
use serde::Deserialize;
use uuid::Uuid;

use super::types::Task;
use crate::{
    constants::{TASK_MATCH_MAX_TOKENS, TASK_MATCH_TEMPERATURE},
    react_loop::ModelClient,
    team::BotInfo,
};

const MATCH_PROMPT: &str = include_str!("../prompts/match.md");

#[derive(Deserialize)]
struct MatchReply {
    bot_id: Option<String>,
}

/// Selects the best matching peer from `candidates` for `task`.
///
/// Short-circuits with zero LLM calls when `candidates` is empty or `task.assigned_to` is set.
pub async fn match_peer(
    model: &dyn ModelClient,
    task: &Task,
    candidates: &[BotInfo],
    model_name: Option<String>,
) -> Result<Option<String>> {
    if candidates.is_empty() {
        return Ok(None);
    }
    if let Some(target) = task
        .assigned_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(candidates
            .iter()
            .any(|c| c.id == target)
            .then(|| target.to_owned()));
    }

    let roster: Vec<String> = candidates
        .iter()
        .map(|b| {
            let role = b.instructions.trim();
            if role.is_empty() {
                format!(
                    "- id: {} | name: {} | instructions: (general)",
                    b.id, b.name
                )
            } else {
                format!("- id: {} | name: {} | instructions: {role}", b.id, b.name)
            }
        })
        .collect();

    let tags = if task.tags.is_empty() {
        "(none)".to_owned()
    } else {
        task.tags.join(", ")
    };
    let input = format!(
        "Task:\n- title: {}\n- tags: {tags}\n- scope: {}\n\nCandidates:\n{}",
        task.title,
        task.scope.trim(),
        roster.join("\n")
    );

    let request = ChatRequest {
        messages: vec![
            Message::new(
                Uuid::new_v4().to_string(),
                Role::System,
                MATCH_PROMPT.trim(),
            ),
            Message::new(Uuid::new_v4().to_string(), Role::User, input),
        ],
        tools: None,
        temperature: Some(TASK_MATCH_TEMPERATURE),
        max_tokens: Some(TASK_MATCH_MAX_TOKENS),
        model: model_name,
        thinking_level: Some(ThinkingLevel::Off),
        ..Default::default()
    };

    let response = ChatResponse::collect(model.stream(request).await?).await?;
    let chosen = parse_bot_id(&response.content);
    Ok(chosen.filter(|id| candidates.iter().any(|c| c.id == *id)))
}

fn parse_bot_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let json_slice = if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        &trimmed[start..=end]
    } else {
        trimmed
    };
    let parsed: MatchReply = serde_json::from_str(json_slice).ok()?;
    parsed
        .bot_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
