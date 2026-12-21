//! Questions a bot puts to the operator: the ask as the bot writes it (one question and its
//! choices), its checked spec, and the request bound to the chat and run of the turn that asks.

use chrono::Utc;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    input_validation::{validate_field_definition, validate_input_spec, MAX_TITLE_CHARS},
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec,
    },
    tool_contract::ToolContext,
};

/// Most choices one question offers: more would make the user read a list, not pick.
pub const MAX_ASK_CHOICES: usize = 6;

/// What a bot asks: one question and the choices it offers. Anything the user would type goes
/// through the chat box instead, and comes back as the reply.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UserInputAsk {
    /// The question, one sentence.
    pub prompt: String,
    /// One line of context under the question.
    pub description: Option<String>,
    /// 2 to 6 choices: labels, or `{label, description, recommended}`.
    #[schemars(length(min = 2, max = 6))]
    pub choices: Vec<ChoiceInput>,
    /// Let the user pick any number of the choices instead of one.
    #[serde(default)]
    pub multiple: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ChoiceInput {
    Label(String),
    Detailed {
        /// What the choice says, and the answer that comes back.
        label: String,
        /// One line under the label: what picking it does.
        description: Option<String>,
        /// Mark the one choice you suggest.
        #[serde(default)]
        recommended: bool,
    },
}

impl ChoiceInput {
    fn into_option(self) -> Result<InputFieldOption> {
        let (label, description, recommended) = match self {
            Self::Label(label) => (label, None, false),
            Self::Detailed {
                label,
                description,
                recommended,
            } => (label, description, recommended),
        };
        let label = label.trim().to_owned();
        if label.is_empty() {
            return Err(AppError::Validation(
                "choice labels must not be empty".to_owned(),
            ));
        }
        Ok(InputFieldOption {
            value: label.clone(),
            label,
            description: optional_trimmed(description),
            recommended,
        })
    }
}

fn resolve_target(ctx: &ToolContext) -> (bool, Option<String>, Option<String>) {
    let peer_home = crate::operator_chat::home_id(&ctx.actor_id);
    let direct_peer = ctx.desktop_turn
        && ctx.turn == crate::caller::Turn::Agent
        && ctx.delegation_depth == 0
        && ctx.root_chat.is_none()
        && ctx.operator_chat_id.as_deref() == Some(peer_home.as_str());
    let (session_id, conversation_id) = match &ctx.root_chat {
        Some(root) => (root.session_id.clone(), Some(root.conversation_id.clone())),
        None if direct_peer => (Some(peer_home.clone()), Some(peer_home)),
        None => (ctx.session_id.clone(), ctx.conversation_id.clone()),
    };
    (direct_peer, session_id, conversation_id)
}

/// Returns whether structured interactive input cards are supported for `ctx`.
pub fn supports_user_input(ctx: &ToolContext) -> bool {
    if crate::agent_loops::is_provisional_context(ctx) {
        return false;
    }
    if ctx.channel_group || ctx.channel_receipt_id.is_some() {
        return false;
    }
    let (_, _, conversation_id) = resolve_target(ctx);
    let Some(conv_id) = conversation_id.as_deref() else {
        return true;
    };
    !(conv_id.starts_with("telegram-dm:")
        || conv_id.starts_with("channel-")
        || conv_id.starts_with("routine:")
        || conv_id.starts_with("group:")
        || conv_id.starts_with("group-")
        || crate::groups::wakes::group_of_conversation(conv_id).is_some())
}

/// Where a question from `ctx` is asked: whether its bot is a direct peer, the session, the
/// conversation and the run. Fails when the turn has no chat and run to ask in.
fn ask_target(ctx: &ToolContext) -> Result<(bool, String, String, String)> {
    if crate::agent_loops::is_provisional_context(ctx) {
        return Err(AppError::Agent(
            "user input is unavailable during a routine run".into(),
        ));
    }
    if !supports_user_input(ctx) {
        return Err(AppError::Agent(
            "request_user_input is only available in desktop conversations".into(),
        ));
    }
    let (direct_peer, session_id, conversation_id) = resolve_target(ctx);
    let session_id = session_id.ok_or_else(|| {
        AppError::Agent("request_user_input requires a websocket session".to_owned())
    })?;
    let conversation_id = conversation_id.ok_or_else(|| {
        AppError::Agent("request_user_input requires a conversation context".to_owned())
    })?;
    let run_id = ctx.run_id.clone().ok_or_else(|| {
        AppError::Agent("request_user_input requires an active run context".to_owned())
    })?;
    Ok((direct_peer, session_id, conversation_id, run_id))
}

/// A question for the user of the chat `ctx` serves, asked as `ctx`'s bot: a teammate's turn
/// asks in its root chat. Fails when the turn has no chat and run to ask in.
pub fn input_request_for(ctx: &ToolContext, spec: InputRequestSpec) -> Result<InputRequest> {
    let (direct_peer, session_id, conversation_id, run_id) = ask_target(ctx)?;
    Ok(InputRequest {
        computer: None,
        paused: None,
        request_id: Uuid::new_v4().to_string(),
        agent_id: (direct_peer || ctx.root_chat.is_some()).then(|| ctx.actor_id.clone()),
        session_id,
        conversation_id,
        run_id: Some(run_id),
        payload: InputRequestPayload { spec },
        created_at: Utc::now().to_rfc3339(),
    })
}

/// `Ok` when the operator follows this turn in a chat they answer in, so a step the boundary
/// reviewer cannot settle may go ahead in front of them; the error says why not otherwise.
pub fn operator_watches(ctx: &ToolContext) -> Result<()> {
    ask_target(ctx).map(|_| ())
}

/// Resolves the human-friendly display name of the calling bot from `bots`, falling back to
/// `"Main"` or the actor identifier when unavailable.
pub async fn bot_display_name(ctx: &ToolContext) -> String {
    let actor = ctx.actor_or_main();
    if let Some(pool) = ctx.run_pool.as_ref() {
        if let Ok(Some((display_name, slug))) = sqlx::query_as::<_, (Option<String>, String)>(
            "SELECT display_name, slug FROM bots \
             WHERE id = ?1 OR slug = ?1 COLLATE NOCASE OR (?2 = 1 AND is_main = 1) \
             ORDER BY (id = ?1) DESC LIMIT 1",
        )
        .bind(actor)
        .bind(i32::from(ctx.actor_is_main || actor == "main"))
        .fetch_optional(pool.as_ref())
        .await
        {
            if let Some(name) = display_name
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
            {
                return name;
            }
            if !slug.trim().is_empty() && slug != "main" {
                return slug;
            }
        }
    }
    if ctx.actor_is_main || actor == "main" {
        "Main".to_owned()
    } else {
        actor.to_owned()
    }
}

/// The spec shown to the user for what a bot asked: one choice question.
pub fn prepare_spec(ask: UserInputAsk) -> Result<InputRequestSpec> {
    let prompt = required_trimmed(Some(ask.prompt), "prompt")?;
    if !(2..=MAX_ASK_CHOICES).contains(&ask.choices.len()) {
        return Err(AppError::Validation(format!(
            "offer 2 to {MAX_ASK_CHOICES} choices; ask for anything the user would type in \
             your message, and they answer in the chat"
        )));
    }
    let options = ask
        .choices
        .into_iter()
        .map(ChoiceInput::into_option)
        .collect::<Result<Vec<_>>>()?;
    if options.iter().filter(|option| option.recommended).count() > 1 {
        return Err(AppError::Validation(
            "mark at most one choice as recommended".to_owned(),
        ));
    }
    let field = InputFieldSpec {
        name: ANSWER_FIELD.to_owned(),
        label: "Answer".to_owned(),
        description: None,
        field_type: if ask.multiple {
            InputFieldType::Multiselect
        } else {
            InputFieldType::Select
        },
        required: true,
        placeholder: None,
        default_value: None,
        min: None,
        max: None,
        min_length: None,
        max_length: None,
        options,
        section: None,
        visible_when: None,
    };
    validate_field_definition(&field)?;
    let (title, description) = question_title(prompt, optional_trimmed(ask.description));
    let spec = InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title,
        description,
        submit_label: None,
        cancel_label: None,
        fields: vec![field],
        sections: Vec::new(),
    };
    validate_input_spec(&spec)?;
    Ok(spec)
}

/// The name a bot's question answers under.
pub const ANSWER_FIELD: &str = "answer";

/// A question's prompt is its title; a prompt too long for a title keeps its
/// first line, shortened, as the title and moves in full to the description.
fn question_title(prompt: String, description: Option<String>) -> (String, Option<String>) {
    if prompt.chars().count() <= MAX_TITLE_CHARS {
        return (prompt, description);
    }
    let first_line = prompt.lines().next().unwrap_or_default().trim_end();
    let title = if first_line.chars().count() <= MAX_TITLE_CHARS {
        first_line.to_owned()
    } else {
        let mut short: String = first_line.chars().take(MAX_TITLE_CHARS - 1).collect();
        short.push('…');
        short
    };
    let description = match description {
        Some(extra) => format!("{prompt}\n\n{extra}"),
        None => prompt,
    };
    (title, Some(description))
}

fn required_trimmed(value: Option<String>, field_name: &str) -> Result<String> {
    let value = value.ok_or_else(|| AppError::Validation(format!("{field_name} is required")))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!(
            "{field_name} must not be empty"
        )));
    }
    Ok(trimmed.to_owned())
}

fn optional_trimmed(value: Option<String>) -> Option<String> {
    value.and_then(|item| {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

#[cfg(test)]
#[path = "user_input_tests.rs"]
mod tests;
