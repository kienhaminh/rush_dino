//! Questions and forms a bot puts to the operator: the ask as the bot writes it, its checked
//! spec, and the request bound to the chat and run of the turn that asks.

use chrono::Utc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    input_validation::{validate_field_definition, validate_input_spec, MAX_TITLE_CHARS},
    system_broker::{
        ApprovalMetadata, InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType,
        InputFormSection, InputRequest, InputRequestKind, InputRequestPayload, InputRequestSpec,
    },
    tool_contract::ToolContext,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UserInputAsk {
    /// `question` asks one thing; `form` asks for several fields at once.
    pub kind: InputRequestKind,
    /// Version of this request format. Leave it out.
    #[schemars(range(min = 1))]
    pub version: Option<u32>,
    /// Columns the fields are laid out in: 1 (default) or 2.
    #[schemars(range(min = 1, max = 2))]
    pub columns: Option<u8>,
    /// Question prompt for `kind=question`
    pub prompt: Option<String>,
    /// Form title for `kind=form`
    pub title: Option<String>,
    /// More context, shown under the question or the form title.
    pub description: Option<String>,
    /// Text on the submit button.
    #[serde(alias = "submitLabel")]
    pub submit_label: Option<String>,
    /// Text on the cancel button.
    #[serde(alias = "cancelLabel")]
    pub cancel_label: Option<String>,
    /// Optional field name for `kind=question`; defaults to `answer`
    pub name: Option<String>,
    /// Optional field label for `kind=question`
    pub label: Option<String>,
    /// Field type for `kind=question`
    #[serde(rename = "type")]
    pub field_type: Option<InputFieldType>,
    /// For `kind=question`: the user must answer before submitting.
    #[serde(default)]
    pub required: bool,
    /// For `kind=question`: hint shown in the empty field.
    pub placeholder: Option<String>,
    /// For `kind=question`: the answer the field starts with.
    #[serde(alias = "defaultValue")]
    pub default_value: Option<Value>,
    /// For `kind=question` number fields: the lowest value allowed.
    pub min: Option<i64>,
    /// For `kind=question` number fields: the highest value allowed.
    pub max: Option<i64>,
    /// For `kind=question` text fields: the fewest characters allowed.
    #[serde(alias = "minLength")]
    pub min_length: Option<usize>,
    /// For `kind=question` text fields: the most characters allowed.
    #[serde(alias = "maxLength")]
    pub max_length: Option<usize>,
    /// For select/multiselect questions: strings or `{label, value}` objects
    #[serde(default, alias = "options")]
    pub choices: Vec<ChoiceInput>,
    /// For `kind=question`: the id of the section in `sections` the field sits in.
    pub section: Option<String>,
    /// For `kind=question`: show the field only while another field holds a given value.
    #[serde(alias = "visibleWhen")]
    pub visible_when: Option<InputFieldCondition>,
    /// Headed groups of fields; a field joins one by naming its id in `section`.
    #[serde(default)]
    pub sections: Vec<InputFormSection>,
    /// For `kind=form`: array of field specs with name, label, type, and optional validation
    #[serde(default)]
    pub fields: Vec<InputFieldDraft>,
    #[serde(default)]
    #[schemars(skip)]
    pub secret: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InputFieldDraft {
    /// Key the answer comes back under.
    pub name: String,
    /// Text shown beside the field.
    pub label: String,
    /// Help shown under the label.
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub field_type: InputFieldType,
    /// The user must fill the field before submitting.
    #[serde(default)]
    pub required: bool,
    /// Hint shown in the empty field.
    pub placeholder: Option<String>,
    /// The value the field starts with.
    #[serde(alias = "defaultValue")]
    pub default_value: Option<Value>,
    /// For number fields: the lowest value allowed.
    pub min: Option<i64>,
    /// For number fields: the highest value allowed.
    pub max: Option<i64>,
    /// For text fields: the fewest characters allowed.
    #[serde(alias = "minLength")]
    pub min_length: Option<usize>,
    /// For text fields: the most characters allowed.
    #[serde(alias = "maxLength")]
    pub max_length: Option<usize>,
    /// For select, radio and multiselect fields: strings or `{label, value}` objects.
    #[serde(default, alias = "options")]
    pub choices: Vec<ChoiceInput>,
    /// The id of the section in `sections` the field sits in.
    pub section: Option<String>,
    /// Show the field only while another field holds a given value.
    #[serde(alias = "visibleWhen")]
    pub visible_when: Option<InputFieldCondition>,
    #[serde(default)]
    #[schemars(skip)]
    pub secret: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ChoiceInput {
    Value(String),
    Labeled { label: String, value: String },
}

impl ChoiceInput {
    fn into_option(self) -> Result<InputFieldOption> {
        match self {
            Self::Value(value) => {
                let normalized = value.trim().to_owned();
                if normalized.is_empty() {
                    return Err(AppError::Validation(
                        "choice values must not be empty".to_owned(),
                    ));
                }
                Ok(InputFieldOption {
                    label: normalized.clone(),
                    value: normalized,
                })
            }
            Self::Labeled { label, value } => {
                let label = label.trim().to_owned();
                let value = value.trim().to_owned();
                if label.is_empty() || value.is_empty() {
                    return Err(AppError::Validation(
                        "choice labels and values must not be empty".to_owned(),
                    ));
                }
                Ok(InputFieldOption { label, value })
            }
        }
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
        || conv_id.starts_with("subagent:")
        || conv_id.starts_with("group:")
        || conv_id.starts_with("group-")
        || crate::groups::wakes::group_of_conversation(conv_id).is_some())
}

/// A question for the user of the chat `ctx` serves, asked as `ctx`'s bot: a teammate's turn
/// asks in its root chat. Fails when the turn has no chat and run to ask in.
pub fn input_request_for(ctx: &ToolContext, spec: InputRequestSpec) -> Result<InputRequest> {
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
    Ok(InputRequest {
        computer: None,
        approval: None,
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

/// Attaches server-owned approval metadata to an operator input request in the turn's chat.
pub fn approval_request_for(
    ctx: &ToolContext,
    spec: InputRequestSpec,
    approval: ApprovalMetadata,
) -> Result<InputRequest> {
    let mut request = input_request_for(ctx, spec)?;
    request.approval = Some(approval);
    Ok(request)
}

/// The spec shown to the user for what a bot asked. Refuses secret fields: whatever is typed
/// reaches the model.
pub fn prepare_spec(ask: UserInputAsk) -> Result<InputRequestSpec> {
    if asks_for_secret(&ask) {
        return Err(AppError::Validation(
            "secret input is not supported: a value typed into a field reaches the model. \
             Credentials are entered in Settings → API Keys."
                .to_owned(),
        ));
    }
    normalize_spec(ask)
}

fn asks_for_secret(args: &UserInputAsk) -> bool {
    let flagged = |secret: &Option<Value>| {
        secret
            .as_ref()
            .is_some_and(|flag| flag != &Value::Bool(false))
    };
    flagged(&args.secret) || args.fields.iter().any(|field| flagged(&field.secret))
}

fn normalize_spec(args: UserInputAsk) -> Result<InputRequestSpec> {
    let version = args.version.unwrap_or(1);
    let columns = args.columns.unwrap_or(1);
    let spec = match args.kind {
        InputRequestKind::Question => {
            let prompt = required_trimmed(args.prompt, "prompt")?;
            let field_type = args.field_type.ok_or_else(|| {
                AppError::Validation("question input requires a field type".to_owned())
            })?;
            if !args.fields.is_empty() {
                return Err(AppError::Validation(
                    "question input does not accept fields; use form instead".to_owned(),
                ));
            }
            let field = normalize_field(InputFieldDraft {
                name: args.name.unwrap_or_else(|| "answer".to_owned()),
                label: args.label.unwrap_or_else(|| "Answer".to_owned()),
                description: None,
                field_type,
                required: args.required,
                placeholder: args.placeholder,
                default_value: args.default_value,
                min: args.min,
                max: args.max,
                min_length: args.min_length,
                max_length: args.max_length,
                choices: args.choices,
                section: args.section,
                visible_when: args.visible_when,
                secret: None,
            })?;
            let (title, description) = question_title(prompt, optional_trimmed(args.description));
            InputRequestSpec {
                version,
                columns,
                kind: InputRequestKind::Question,
                title,
                description,
                submit_label: optional_trimmed(args.submit_label),
                cancel_label: optional_trimmed(args.cancel_label),
                fields: vec![field],
                sections: normalize_sections(args.sections)?,
            }
        }
        InputRequestKind::Form => {
            let title = required_trimmed(args.title, "title")?;
            if args.field_type.is_some()
                || !args.choices.is_empty()
                || args.prompt.is_some()
                || args.section.is_some()
                || args.visible_when.is_some()
            {
                return Err(AppError::Validation(
                    "form input must define fields[] instead of question-only properties"
                        .to_owned(),
                ));
            }
            if args.fields.is_empty() {
                return Err(AppError::Validation(
                    "form input requires at least one field".to_owned(),
                ));
            }
            let mut fields = Vec::with_capacity(args.fields.len());
            for field in args.fields {
                fields.push(normalize_field(field)?);
            }
            InputRequestSpec {
                version,
                columns,
                kind: InputRequestKind::Form,
                title,
                description: optional_trimmed(args.description),
                submit_label: optional_trimmed(args.submit_label),
                cancel_label: optional_trimmed(args.cancel_label),
                fields,
                sections: normalize_sections(args.sections)?,
            }
        }
    };
    validate_input_spec(&spec)?;
    Ok(spec)
}

fn normalize_sections(sections: Vec<InputFormSection>) -> Result<Vec<InputFormSection>> {
    sections
        .into_iter()
        .map(|section| {
            Ok(InputFormSection {
                id: required_trimmed(Some(section.id), "section.id")?,
                title: required_trimmed(Some(section.title), "section.title")?,
                description: optional_trimmed(section.description),
            })
        })
        .collect()
}

fn normalize_field(field: InputFieldDraft) -> Result<InputFieldSpec> {
    let name = required_trimmed(Some(field.name), "field.name")?;
    let label = required_trimmed(Some(field.label), "field.label")?;
    let options = field
        .choices
        .into_iter()
        .map(ChoiceInput::into_option)
        .collect::<Result<Vec<_>>>()?;
    let field = InputFieldSpec {
        name,
        label,
        description: optional_trimmed(field.description),
        field_type: field.field_type,
        required: field.required,
        placeholder: optional_trimmed(field.placeholder),
        default_value: field.default_value,
        min: field.min,
        max: field.max,
        min_length: field.min_length,
        max_length: field.max_length,
        options,
        section: field.section.and_then(|section| {
            let trimmed = section.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }),
        visible_when: field.visible_when,
    };
    validate_field_definition(&field)?;
    Ok(field)
}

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
