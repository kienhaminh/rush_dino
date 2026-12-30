use std::{path::PathBuf, sync::Arc};

use crate::{
    engine::present_message::PresentMessageResult,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    user_input::{prepare_spec, supports_user_input, ChoiceInput, UserInputAsk},
};
use async_trait::async_trait;
use rushdino_common::{
    rich_content::{
        RichContentBlock, MAX_UI_WIDGET_SPEC_BYTES, MAX_UI_WIDGET_SUMMARY_CHARS,
        MAX_UI_WIDGET_TITLE_CHARS,
    },
    AppError, RefusalKind, Result, RichContent,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

pub struct SendUserTool {
    pool: Arc<SqlitePool>,
    home_dir: Option<PathBuf>,
    commit_notifier: Option<Arc<crate::ConversationCommitNotifier>>,
}
impl SendUserTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            home_dir: None,
            commit_notifier: None,
        }
    }

    pub fn with_home_dir(mut self, home_dir: PathBuf) -> Self {
        self.home_dir = Some(home_dir);
        self
    }

    pub fn with_commit_notifier(
        mut self,
        notifier: Arc<crate::ConversationCommitNotifier>,
    ) -> Self {
        self.commit_notifier = Some(notifier);
        self
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SendUserUi {
    Spec(Map<String, Value>),
    Yaml(#[schemars(length(min = 1, max = MAX_UI_WIDGET_SPEC_BYTES))] String),
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendUserArgs {
    #[serde(default)]
    #[schemars(length(max = 20000))]
    pub text: String,
    #[serde(default)]
    #[schemars(length(min = 2, max = 6))]
    pub choices: Option<Vec<ChoiceInput>>,
    #[serde(default)]
    pub ui: Option<SendUserUi>,
    #[serde(default)]
    pub(crate) attachments: Vec<super::send_attachments::Attachment>,
    #[serde(default, rename = "final")]
    pub is_final: bool,
}

#[async_trait]
impl TypedTool for SendUserTool {
    type Args = SendUserArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SEND_USER;

    /// A group turn speaks in the group, with its answer or `group_chat` `send_message`. What
    /// it sent here would stay in the bot's own transcript, which nobody reads.
    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.trigger != crate::runtime_context::RunTrigger::Heartbeat
            && !ctx
                .conversation_id
                .as_deref()
                .is_some_and(|id| crate::groups::wakes::group_of_conversation(id).is_some())
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Messaging)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if ctx.trigger == crate::runtime_context::RunTrigger::Heartbeat {
            return Err(AppError::Conflict(
                "Return the heartbeat result for notification review.".into(),
            ));
        }
        if (args.ui.is_some() || args.choices.is_some() || !args.attachments.is_empty())
            && crate::channel_turn::serves_telegram(ctx)
        {
            return Err(AppError::forbidden(
                "send_user_not_available",
                "Telegram accepts text only. Omit ui, choices and attachments.",
            ));
        }
        if args.is_final {
            if let Some(run) = ctx.run_id.as_deref() {
                if crate::tasks::TaskStore::new(self.pool.clone())
                    .has_task_reply(run)
                    .await?
                {
                    return Err(AppError::Conflict(
                        "The Board will deliver this result. End the turn.".into(),
                    ));
                }
            }
        }
        let ui_widget = match (args.ui, args.choices) {
            (Some(_), Some(_)) => {
                return Err(AppError::Validation("Use either choices or ui".into()))
            }
            (_, Some(_)) if !supports_user_input(ctx) => {
                return Err(AppError::forbidden(
                    "send_user_not_available",
                    "Choices require a desktop conversation.",
                ))
            }
            (None, Some(choices)) => Some(choice_widget(&args.text, choices)?),
            (Some(ui), None) => Some(build_ui_widget(ui, &args.text)?),
            (None, None) => None,
        };
        let sent = crate::bot_messages::send(
            self.pool.as_ref(),
            ctx,
            &args.text,
            ui_widget,
            &args.attachments,
            self.home_dir.as_deref(),
            args.is_final,
        )
        .await?;
        if let Some(notifier) = &self.commit_notifier {
            notifier.notify_conversation(&sent.conversation_id);
        }
        let output = if args.is_final {
            json!({"message_id": sent.id, "status": "sent", "final": true, "note": "Your turn ends now; do not write anything more."})
        } else {
            json!({"message_id": sent.id, "status": "sent"})
        }
        .to_string();
        PresentMessageResult::with_output(output, sent.content).encode()
    }
}

/// Each button sends its visible label as a new chat message. No pending input request.
fn choice_widget(text: &str, choices: Vec<ChoiceInput>) -> Result<RichContentBlock> {
    let question = prepare_spec(UserInputAsk {
        prompt: text.to_owned(),
        description: None,
        choices,
        multiple: false,
    })?;
    let mut blocks = Vec::new();
    let mut labels = Vec::new();
    for option in &question.fields[0].options {
        // Widgets expand expressions in labels and actions. Choices must stay literal.
        if option.label.contains("{{")
            || option
                .description
                .as_deref()
                .is_some_and(|d| d.contains("{{"))
        {
            return Err(AppError::Validation("Use literal text in choices".into()));
        }
        labels.push(option.label.as_str());
        blocks.push(json!({
            "type":"button",
            "label":option.label,
            "action":{"send":option.label},
            "style":if option.recommended {"primary"} else {"secondary"}
        }));
        if let Some(description) = &option.description {
            blocks.push(json!({"type":"text","style":"muted","text":description}));
        }
    }
    let spec = Map::from_iter([
        ("title".into(), json!("Choices")),
        ("blocks".into(), json!(blocks)),
    ]);
    build_ui_widget(SendUserUi::Spec(spec), &labels.join(", "))
}

fn invalid_spec(message: impl Into<String>) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: "send_user_invalid_ui",
        message: format!(
            "{} (load skill `interactive-ui` for valid widget schemas)",
            message.into()
        ),
    }
}

fn build_ui_widget(ui: SendUserUi, fallback_summary: &str) -> Result<RichContentBlock> {
    let spec_value = match ui {
        SendUserUi::Yaml(yaml) => {
            RichContent::parse_ui_yaml(&yaml).map_err(|err| invalid_spec(err.to_string()))?
        }
        SendUserUi::Spec(fields) => {
            let spec = Value::Object(fields);
            if serde_json::to_vec(&spec).map_or(usize::MAX, |bytes| bytes.len())
                > MAX_UI_WIDGET_SPEC_BYTES
            {
                return Err(invalid_spec(format!(
                    "ui_widget spec exceeds {MAX_UI_WIDGET_SPEC_BYTES} bytes"
                )));
            }
            spec
        }
    };
    validate_ui_spec(&spec_value)?;

    let title = spec_value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Interactive view");
    let title = truncate_chars(title, MAX_UI_WIDGET_TITLE_CHARS);

    let summary_src = spec_value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_summary.trim());
    let summary_raw = if summary_src.is_empty() {
        title.as_str()
    } else {
        summary_src
    };
    let summary = truncate_chars(summary_raw, MAX_UI_WIDGET_SUMMARY_CHARS);

    Ok(RichContentBlock::UiWidget {
        id: format!("ui:{}", Uuid::new_v4()),
        title,
        spec: spec_value,
        summary,
    })
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        return raw.to_owned();
    }
    let mut out: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// How many issues a refusal names; the rest are only counted.
const SHOWN_ISSUES: usize = 5;

/// Refuses a spec with anything the desktop would leave out, so the bot fixes it first.
fn validate_ui_spec(spec: &Value) -> Result<()> {
    let issues = rushdino_widgets::check(spec);
    if issues.is_empty() {
        return Ok(());
    }
    let mut message = issues
        .iter()
        .take(SHOWN_ISSUES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("; ");
    if issues.len() > SHOWN_ISSUES {
        message.push_str(&format!("; and {} more", issues.len() - SHOWN_ISSUES));
    }
    Err(invalid_spec(message))
}

#[cfg(test)]
#[path = "send_user_tests.rs"]
mod tests;
