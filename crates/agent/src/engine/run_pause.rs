//! A routine run nobody is watching pauses at its step limit and asks the user, in the chat its
//! results go to, whether to keep going, instead of ending there. A check of its steps says how it
//! was going: still getting somewhere, has something to show, or going round in circles. Keep
//! going gives it a fresh step allowance; Stop here, no answer while the question waits, or a
//! question that could not be put, ends it with the tools-off last step every other run gets.

use serde::Deserialize;

use rushdino_common::Result;

use crate::{
    runtime_context::ToolExecutionContext,
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestResult, InputRequestSpec, InputRequestStatus, PausedVerdict, RunPausedMetadata,
    },
};

/// The field of the pause question, and its two answers.
pub(crate) const PAUSE_FIELD: &str = "choice";
pub(crate) const KEEP_GOING: &str = "keep_going";
pub(crate) const STOP_HERE: &str = "stop";

/// What the run is asked, with tools off, to judge how it is going.
pub(crate) const CHECK_PROMPT: &str =
    include_str!("../../../catalog/prompts/recovery/pause-check.md");

const SUMMARY_MAX_CHARS: usize = 240;
const DETAIL_MAX_CHARS: usize = 600;
const DESCRIPTION_MAX_CHARS: usize = 1_000;

/// How the run was going, as its check found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PauseCheck {
    pub verdict: PausedVerdict,
    pub summary: String,
    pub found: Option<String>,
    pub repeated: Option<String>,
}

/// Whether `ctx`'s run pauses and asks at its step limit: a routine's own run, not a turn it
/// handed work to, whose results go to a chat that can show the question.
pub(crate) fn pauses_at_limit(ctx: &ToolExecutionContext) -> bool {
    ctx.pause_operator.is_some()
        && ctx.delegation_depth == 0
        && ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| id.starts_with("routine:"))
        && crate::user_input::supports_user_input(ctx)
}

fn clip(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn non_empty(text: Option<String>, max_chars: usize) -> Option<String> {
    text.map(|text| clip(&text, max_chars))
        .filter(|text| !text.is_empty())
}

/// The check the model wrote: the first JSON object in `text`. `None` when there is none, its
/// verdict is unknown or its summary is empty.
pub(crate) fn parse_check(text: &str) -> Option<PauseCheck> {
    #[derive(Deserialize)]
    struct Raw {
        verdict: PausedVerdict,
        summary: String,
        #[serde(default)]
        found: Option<String>,
        #[serde(default)]
        repeated: Option<String>,
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let raw: Raw = serde_json::from_str(text.get(start..=end)?).ok()?;
    let summary = clip(&raw.summary, SUMMARY_MAX_CHARS);
    if summary.is_empty() {
        return None;
    }
    Some(PauseCheck {
        verdict: raw.verdict,
        summary,
        found: non_empty(raw.found, DETAIL_MAX_CHARS)
            .filter(|_| raw.verdict == PausedVerdict::Found),
        repeated: non_empty(raw.repeated, DETAIL_MAX_CHARS)
            .filter(|_| raw.verdict == PausedVerdict::Looping),
    })
}

/// The check when the model gave none.
pub(crate) fn fallback_check(steps: usize) -> PauseCheck {
    PauseCheck {
        verdict: PausedVerdict::Progressing,
        summary: format!("Worked through {steps} steps so far."),
        found: None,
        repeated: None,
    }
}

/// The answer the check points to, picked to start with.
fn recommended(verdict: PausedVerdict) -> &'static str {
    match verdict {
        PausedVerdict::Progressing => KEEP_GOING,
        PausedVerdict::Found | PausedVerdict::Looping => STOP_HERE,
    }
}

fn title(verdict: PausedVerdict) -> &'static str {
    match verdict {
        PausedVerdict::Progressing => "Keep going?",
        PausedVerdict::Found => "Here's what I found",
        PausedVerdict::Looping => "Something's wrong",
    }
}

/// The question as any app draws a question, for one that has no card for a paused run.
pub(crate) fn pause_spec(card: &RunPausedMetadata) -> InputRequestSpec {
    let who = card.routine.as_deref().map_or_else(
        || format!("{}'s routine", card.bot_name),
        |name| format!("{} ({name})", card.bot_name),
    );
    let mut description = format!("{who} paused after {} steps. {}", card.steps, card.summary);
    if let Some(detail) = card.found.as_deref().or(card.repeated.as_deref()) {
        description.push_str("\n\n");
        description.push_str(detail);
    }
    let pick = recommended(card.verdict);
    let option = |label: &str, value: &str| InputFieldOption {
        recommended: value == pick,
        ..InputFieldOption::new(label, value)
    };
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: title(card.verdict).to_owned(),
        description: Some(clip(&description, DESCRIPTION_MAX_CHARS)),
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: card.field_name.clone(),
            label: "Answer".to_owned(),
            description: None,
            field_type: InputFieldType::Radio,
            required: true,
            placeholder: None,
            default_value: Some(serde_json::Value::String(
                recommended(card.verdict).to_owned(),
            )),
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: vec![
                option("Keep going", &card.keep_going_value),
                option("Stop here", &card.stop_value),
            ],
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
}

/// The pause question for `ctx`'s run, asked as its bot in the chat its results go to.
pub(crate) fn pause_request(
    ctx: &ToolExecutionContext,
    bot_name: String,
    routine: Option<String>,
    check: PauseCheck,
    steps: usize,
) -> Result<InputRequest> {
    let card = RunPausedMetadata {
        bot_name,
        routine,
        verdict: check.verdict,
        summary: check.summary,
        found: check.found,
        repeated: check.repeated,
        steps,
        field_name: PAUSE_FIELD.to_owned(),
        keep_going_value: KEEP_GOING.to_owned(),
        stop_value: STOP_HERE.to_owned(),
    };
    let mut request = crate::user_input::input_request_for(ctx, pause_spec(&card))?;
    request.paused = Some(card);
    Ok(request)
}

/// Whether the user's answer keeps the run going.
pub(crate) fn keeps_going(result: &InputRequestResult) -> bool {
    result.status == InputRequestStatus::Submitted
        && result
            .values
            .as_ref()
            .and_then(|values| values.get(PAUSE_FIELD))
            .and_then(serde_json::Value::as_str)
            == Some(KEEP_GOING)
}

/// The name of the routine `ctx`'s run belongs to.
async fn routine_name(ctx: &ToolExecutionContext) -> Option<String> {
    let pool = ctx.run_pool.as_ref()?;
    let message_id = ctx.conversation_id.as_deref()?.strip_prefix("routine:")?;
    sqlx::query_scalar::<_, String>(
        "SELECT l.name FROM agent_messages m JOIN agent_loops l ON l.id = m.loop_id WHERE m.id = ?",
    )
    .bind(message_id)
    .fetch_optional(pool.as_ref())
    .await
    .ok()
    .flatten()
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
}

/// Puts the pause question to the user and waits for the answer. True keeps the run going;
/// anything else, the question's wait running out included, stops it.
pub(crate) async fn ask(ctx: &ToolExecutionContext, check: PauseCheck, steps: usize) -> bool {
    let Some(operator) = ctx.pause_operator.as_ref() else {
        return false;
    };
    let bot_name = crate::user_input::bot_display_name(ctx).await;
    let bot_name = if bot_name == "main" {
        "Main".to_owned()
    } else {
        bot_name
    };
    let routine = routine_name(ctx).await;
    let request = match pause_request(ctx, bot_name, routine, check, steps) {
        Ok(request) => request,
        Err(error) => {
            tracing::warn!(%error, "a paused routine run could not ask the user");
            return false;
        }
    };
    match crate::runtime::interrupt_on_abort(Some(ctx), operator.request_user_input(request)).await
    {
        Ok(result) => keeps_going(&result),
        Err(error) => {
            tracing::info!(%error, "a paused routine run got no answer and stops");
            false
        }
    }
}

#[cfg(test)]
#[path = "run_pause_tests.rs"]
mod tests;
