//! The boundary reviewer (sandbox plan GĐ3): a separate, tool-free model call that compares an
//! action a bot wants beyond its boundary with the operator's request. Connector actions,
//! requests to widen a command's sandbox, a command run once without the shell guard and a bot's
//! first visit or act on a site in the browser all go through it, in every kind of turn, and
//! nobody is asked: the operator wants no approval prompts (2026-12-21). It answers ALLOW, DENY
//! with a reason the bot is given, or UNCERTAIN; only DENY stops the action. A missing request or
//! model, a CLI model (which may run its own tools), anything that looks like a secret, an error
//! and a timeout all count as UNCERTAIN. In an outside chat only the paired operator's own
//! message may do any of these ([`from_outsider`]). What a page of My Space does is judged here
//! too, by its own rule (`crate::engine::page_requests`).
use std::time::Duration;

use rushdino_common::models::{Message, Role, ToolImage, UserAttachment};
use rushdino_providers::{
    types::{ChatRequest, CliSandbox, ThinkingLevel},
    Provider,
};
use serde_json::Value;

use crate::tool_contract::ToolContext;

/// What the reviewer decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Review {
    Allow,
    /// Refused, with the reviewer's reason for the bot (may be empty).
    Deny(String),
    Uncertain,
}

/// The largest review input sent to the model; a larger one is not reviewed.
const MAX_INPUT: usize = 8192;
/// How long the reviewer has to answer.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The longest reason passed back to the bot.
const MAX_REASON: usize = 300;

/// Reviews `action` (the exact thing the bot wants, as JSON) against the request that started
/// `ctx`'s turn, under `system`, the reviewer's instructions for this kind of boundary.
/// `max_tokens` bounds the answer: a bare verdict needs few, a reason more.
pub async fn review(ctx: &ToolContext, system: &str, action: Value, max_tokens: u32) -> Review {
    parse(&review_answer(ctx, system, action, max_tokens, None).await)
}

pub(crate) async fn review_computer(
    ctx: &ToolContext,
    system: &str,
    action: Value,
    max_tokens: u32,
) -> Review {
    parse(&computer_answer(ctx, system, action, max_tokens).await)
}

// Keep speculative tree reviews on a separate connection from desktop decisions.
pub(crate) async fn computer_answer(
    ctx: &ToolContext,
    system: &str,
    action: Value,
    max_tokens: u32,
) -> String {
    let key = crate::prompt_cache::computer_session(ctx).map(|key| format!("{key}:review"));
    review_answer(ctx, system, action, max_tokens, key).await
}

async fn review_answer(
    ctx: &ToolContext,
    system: &str,
    action: Value,
    max_tokens: u32,
    key: Option<String>,
) -> String {
    let Some(request) = ctx
        .action_request
        .as_deref()
        .filter(|request| !request.trim().is_empty())
    else {
        return String::new();
    };
    let Some(provider) = ctx.turn_provider.as_ref() else {
        return String::new();
    };
    // CLI agents may invoke their own tools even when no tools are supplied.
    if matches!(provider.as_ref(), Provider::CliHeadless(_)) || holds_secret(request) {
        return String::new();
    }
    let evidence = key
        .as_ref()
        .and_then(|_| ctx.live_window.review_image(ctx, &action));
    let mut payload = serde_json::json!({ "human_request":request, "action":action });
    if matches!(evidence, Some((_, true))) {
        payload["previous_completed_on_same_window"] = serde_json::json!("Live accessibility tree read completed for the exact attached frame before these actions.");
    }
    let input = payload.to_string();
    if input.len() > MAX_INPUT || holds_secret(&input) {
        return String::new();
    }
    judge_with_cache(
        provider,
        None,
        system,
        input,
        max_tokens,
        key,
        evidence.map(|(image, _)| image),
    )
    .await
}

/// One reviewer call to `provider`: `system` are its instructions, `input` the request and the
/// action. The caller has checked the input's size and that it holds no secret.
pub(crate) async fn judge(
    provider: &Provider,
    model: Option<String>,
    system: &str,
    input: String,
    max_tokens: u32,
) -> Review {
    parse(&judge_with_cache(provider, model, system, input, max_tokens, None, None).await)
}

async fn judge_with_cache(
    provider: &Provider,
    model: Option<String>,
    system: &str,
    input: String,
    max_tokens: u32,
    prompt_cache_key: Option<String>,
    frame: Option<ToolImage>,
) -> String {
    let mut user = Message::new(uuid::Uuid::new_v4().to_string(), Role::User, input);
    if let Some(frame) = frame {
        user.attachments.push(UserAttachment::Image(frame));
    }
    let review = ChatRequest {
        prompt_cache_key,
        model,
        messages: vec![
            Message::new(
                uuid::Uuid::new_v4().to_string(),
                Role::System,
                system.to_owned(),
            ),
            user,
        ],
        tools: None,
        temperature: Some(0.0),
        max_tokens: Some(max_tokens),
        thinking_level: Some(ThinkingLevel::Off),
        cli_sandbox: CliSandbox::ChannelRestricted,
        ..Default::default()
    };
    match tokio::time::timeout(TIMEOUT, provider.chat(review)).await {
        Ok(Ok(response)) if response.tool_calls.is_empty() => response.content,
        _ => String::new(),
    }
}

/// True for a turn from an outside chat (Telegram) that the paired operator did not send
/// directly: there nobody's request may act with the operator's power, whatever the reviewer
/// says.
pub async fn from_outsider(ctx: &ToolContext) -> bool {
    match crate::channel_turn::channel_of_context(ctx) {
        Some(channel) => {
            !crate::action_origin::channel_request_is_from_operator(ctx, &channel).await
        }
        None => false,
    }
}

/// The verdict on the answer's first word; after DENY, the rest is the reason.
pub fn parse(answer: &str) -> Review {
    let answer = answer.trim();
    let normalized = answer
        .trim_matches(|c: char| matches!(c, '`' | '*' | '.' | '!'))
        .trim();
    if normalized == "ALLOW" {
        return Review::Allow;
    }
    let (word, rest) = answer
        .split_once(|c: char| c.is_whitespace() || c == ':' || c == '.' || c == '-')
        .unwrap_or((answer, ""));
    match word {
        "DENY" => {
            let reason: String = rest
                .trim_start_matches([':', '.', '-', ' ', '\n'])
                .trim()
                .chars()
                .take(MAX_REASON)
                .collect();
            Review::Deny(reason)
        }
        _ => Review::Uncertain,
    }
}

/// Whether `text` looks like it holds a credential, which is never sent to a reviewer.
pub fn holds_secret(text: &str) -> bool {
    rushdino_security::validation::screen_agent_output(text.as_bytes(), None).is_err()
}

#[cfg(test)]
#[path = "boundary_review_tests.rs"]
mod tests;
