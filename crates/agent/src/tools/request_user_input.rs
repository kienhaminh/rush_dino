use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    input_validation::{validate_field_definition, validate_input_spec, MAX_TITLE_CHARS},
    system_broker::{
        InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType, InputFormSection,
        InputRequest, InputRequestKind, InputRequestPayload, InputRequestSpec, SharedSystemBroker,
    },
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

pub struct RequestUserInputTool {
    broker: SharedSystemBroker,
}

impl RequestUserInputTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestUserInputArgs {
    kind: InputRequestKind,
    version: Option<u32>,
    columns: Option<u8>,
    prompt: Option<String>,
    title: Option<String>,
    description: Option<String>,
    submit_label: Option<String>,
    cancel_label: Option<String>,
    name: Option<String>,
    label: Option<String>,
    #[serde(rename = "type")]
    field_type: Option<InputFieldType>,
    #[serde(default)]
    required: bool,
    placeholder: Option<String>,
    default_value: Option<Value>,
    min: Option<i64>,
    max: Option<i64>,
    min_length: Option<usize>,
    max_length: Option<usize>,
    #[serde(default, alias = "options")]
    choices: Vec<ChoiceInput>,
    section: Option<String>,
    visible_when: Option<InputFieldCondition>,
    #[serde(default)]
    sections: Vec<InputFormSection>,
    #[serde(default)]
    fields: Vec<InputFieldArgs>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputFieldArgs {
    name: String,
    label: String,
    description: Option<String>,
    #[serde(rename = "type")]
    field_type: InputFieldType,
    #[serde(default)]
    required: bool,
    placeholder: Option<String>,
    default_value: Option<Value>,
    min: Option<i64>,
    max: Option<i64>,
    min_length: Option<usize>,
    max_length: Option<usize>,
    #[serde(default, alias = "options")]
    choices: Vec<ChoiceInput>,
    section: Option<String>,
    visible_when: Option<InputFieldCondition>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ChoiceInput {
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

#[async_trait]
impl Tool for RequestUserInputTool {
    fn name(&self) -> &str {
        "request_user_input"
    }

    fn description(&self) -> &str {
        "Ask the workspace user for informational input through a question or form, pause the current run, and resume when they respond. Forms collect data only and do not grant permissions."
    }

    fn parameters(&self) -> Value {
        let choice_items = json!({
            "oneOf": [
                {"type": "string"},
                {
                    "type": "object",
                    "properties": {
                        "label": {"type": "string"},
                        "value": {"type": "string"}
                    },
                    "required": ["label", "value"]
                }
            ]
        });
        let field_type_enum = json!({
            "type": "string",
            "enum": ["text", "textarea", "select", "radio", "multiselect", "boolean", "checkbox", "number", "date"]
        });
        let field_properties = json!({
            "name": {"type": "string", "maxLength": 64},
            "label": {"type": "string", "maxLength": 160},
            "description": {"type": "string", "maxLength": 1024},
            "type": field_type_enum,
            "required": {"type": "boolean"},
            "placeholder": {"type": "string", "maxLength": 256},
            "defaultValue": {},
            "min": {"type": "integer"},
            "max": {"type": "integer"},
            "minLength": {"type": "integer", "maximum": 4096},
            "maxLength": {"type": "integer", "maximum": 4096},
            "choices": {"type": "array", "maxItems": 64, "items": choice_items.clone()},
            "options": {"type": "array", "maxItems": 64, "items": choice_items.clone()},
            "section": {"type": "string", "maxLength": 64},
            "visibleWhen": {
                "type": "object",
                "required": ["field", "equals"],
                "properties": {
                    "field": {"type": "string"},
                    "equals": {}
                }
            }
        });
        let fields_items = json!({
            "type": "object",
            "required": ["name", "label", "type"],
            "properties": field_properties.clone()
        });
        json!({
            "type": "object",
            "required": ["kind"],
            "additionalProperties": false,
            "properties": {
                "kind": {"type": "string", "enum": ["question", "form"]},
                "version": {"type": "integer", "minimum": 1},
                "columns": {"type": "integer", "enum": [1, 2]},
                "prompt": {"type": "string", "description": "Question prompt for kind=question"},
                "title": {"type": "string", "description": "Form title for kind=form"},
                "description": {"type": "string", "maxLength": 1024},
                "submitLabel": {"type": "string", "maxLength": 160},
                "cancelLabel": {"type": "string", "maxLength": 160},
                "name": {"type": "string", "description": "Optional field name for kind=question; defaults to answer"},
                "label": {"type": "string", "description": "Optional field label for kind=question"},
                "type": {"type": "string", "enum": ["text", "textarea", "select", "radio", "multiselect", "boolean", "checkbox", "number", "date"], "description": "Field type for kind=question"},
                "required": {"type": "boolean"},
                "placeholder": {"type": "string", "maxLength": 256},
                "defaultValue": {},
                "min": {"type": "integer"},
                "max": {"type": "integer"},
                "minLength": {"type": "integer", "maximum": 4096},
                "maxLength": {"type": "integer", "maximum": 4096},
                "choices": {
                    "type": "array",
                    "description": "For select/multiselect questions: strings or {label, value} objects",
                    "maxItems": 64,
                    "items": choice_items
                },
                "options": {"type": "array", "maxItems": 64, "items": choice_items.clone()},
                "section": {"type": "string", "maxLength": 64},
                "visibleWhen": {
                    "type": "object",
                    "required": ["field", "equals"],
                    "properties": {"field": {"type": "string"}, "equals": {}}
                },
                "sections": {
                    "type": "array",
                    "maxItems": 8,
                    "items": {
                        "type": "object",
                        "required": ["id", "title"],
                        "properties": {
                            "id": {"type": "string", "maxLength": 64},
                            "title": {"type": "string", "maxLength": 160},
                            "description": {"type": "string", "maxLength": 1024}
                        }
                    }
                },
                "fields": {
                    "type": "array",
                    "description": "For kind=form: array of field specs with name, label, type, and optional validation",
                    "maxItems": 32,
                    "items": fields_items
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        if asks_for_secret(&args) {
            return Err(AppError::Validation(
                "secret input is not supported: a value typed into a field reaches the model. \
                 Credentials are entered in Settings → API Keys."
                    .to_owned(),
            ));
        }
        let args: RequestUserInputArgs =
            serde_json::from_value(args).map_err(|err| AppError::Validation(err.to_string()))?;
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Agent(
                "request_user_input requires a workspace chat execution context".to_owned(),
            )
        })?;
        let (session_id, conversation_id) = match context.root_chat {
            Some(root) => (root.session_id, Some(root.conversation_id)),
            None => (context.session_id, context.conversation_id),
        };
        let session_id = session_id.ok_or_else(|| {
            AppError::Agent("request_user_input requires a websocket session".to_owned())
        })?;
        let conversation_id = conversation_id.ok_or_else(|| {
            AppError::Agent("request_user_input requires a conversation context".to_owned())
        })?;
        let run_id = context.run_id.ok_or_else(|| {
            AppError::Agent("request_user_input requires an active run context".to_owned())
        })?;

        let spec = normalize_spec(args)?;
        let result = self
            .broker
            .request_user_input(InputRequest {
                request_id: Uuid::new_v4().to_string(),
                session_id,
                conversation_id,
                run_id: Some(run_id),
                payload: InputRequestPayload {
                    spec,
                    approval: None,
                },
                created_at: Utc::now().to_rfc3339(),
            })
            .await?;

        serde_json::to_string_pretty(&result)
            .map_err(|err| AppError::Agent(format!("failed to serialize input result: {err}")))
    }
}

fn asks_for_secret(args: &Value) -> bool {
    let flagged = |value: &Value| {
        value
            .get("secret")
            .is_some_and(|flag| flag != &Value::Bool(false))
    };
    flagged(args)
        || args
            .get("fields")
            .and_then(Value::as_array)
            .is_some_and(|fields| fields.iter().any(flagged))
}

fn normalize_spec(args: RequestUserInputArgs) -> Result<InputRequestSpec> {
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
            let field = normalize_field(InputFieldArgs {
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

fn normalize_field(field: InputFieldArgs) -> Result<InputFieldSpec> {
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
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;

    use super::*;
    use crate::{
        system_broker::{InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker},
        tools::bash::{with_tool_execution_context, ToolExecutionContext},
    };

    struct MockBroker {
        last_request: Mutex<Option<InputRequest>>,
        response: InputRequestResult,
    }

    #[async_trait]
    impl SystemBroker for MockBroker {
        async fn execute_shell(&self, _request: ShellExecRequest) -> Result<ShellExecResult> {
            Err(AppError::Agent("unexpected shell execution".to_owned()))
        }

        async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
            *self
                .last_request
                .lock()
                .expect("mock broker mutex should not be poisoned") = Some(request);
            Ok(self.response.clone())
        }
    }

    fn context() -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some("session-1".to_owned()),
            conversation_id: Some("conv-1".to_owned()),
            run_id: Some("run-1".to_owned()),
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: crate::caller::PermissionPolicy::default(),
            permission_task: None,
            workspace_override: None,
            workspace_fenced: false,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn question_mode_normalizes_and_forwards_request() {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::submitted(json!({"answer": "rushdino"})),
        });
        let tool = RequestUserInputTool::new(broker.clone());

        let output = with_tool_execution_context(
            context(),
            tool.execute(json!({
                "kind": "question",
                "prompt": "Which project should I target?",
                "type": "select",
                "choices": ["rushdino", {"label": "Mobile Gateway", "value": "mobile-gateway"}],
                "required": true
            })),
        )
        .await
        .expect("tool should succeed");

        let request = broker
            .last_request
            .lock()
            .expect("mock broker mutex should not be poisoned")
            .clone()
            .expect("broker should receive request");
        assert_eq!(request.session_id, "session-1");
        assert_eq!(request.conversation_id, "conv-1");
        assert_eq!(request.run_id.as_deref(), Some("run-1"));
        assert_eq!(request.payload.spec.kind, InputRequestKind::Question);
        assert_eq!(request.payload.spec.title, "Which project should I target?");
        assert_eq!(request.payload.spec.fields[0].name, "answer");
        assert_eq!(
            request.payload.spec.fields[0].field_type,
            InputFieldType::Select
        );
        assert_eq!(request.payload.spec.fields[0].options.len(), 2);

        let parsed: Value = serde_json::from_str(&output).expect("output should be valid JSON");
        assert_eq!(parsed["status"], "submitted");
        assert_eq!(parsed["values"]["answer"], "rushdino");
    }

    #[tokio::test]
    async fn a_long_question_keeps_its_first_line_as_title_and_all_of_it_as_description() {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::submitted(json!({"answer": "yes"})),
        });
        let tool = RequestUserInputTool::new(broker.clone());
        let path = format!("/var/folders/{}/draft.md", "x".repeat(300));
        let prompt = format!("Confirm I should rename:\n{path}\n-> final.md");

        with_tool_execution_context(
            context(),
            tool.execute(json!({
                "kind": "question",
                "prompt": prompt,
                "type": "radio",
                "choices": ["yes", "no"],
                "description": "final.md does not exist yet."
            })),
        )
        .await
        .expect("a long prompt should not fail validation");

        let spec = broker
            .last_request
            .lock()
            .expect("mock broker mutex should not be poisoned")
            .clone()
            .expect("broker should receive request")
            .payload
            .spec;
        assert_eq!(spec.title, "Confirm I should rename:");
        let description = spec.description.expect("description keeps the prompt");
        assert!(description.contains(&path));
        assert!(description.ends_with("final.md does not exist yet."));
    }

    #[test]
    fn a_long_single_line_question_is_shortened_to_fit_the_title() {
        let prompt = "y".repeat(500);
        let (title, description) = question_title(prompt.clone(), None);
        assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
        assert!(title.ends_with('…'));
        assert_eq!(description.as_deref(), Some(prompt.as_str()));
    }

    #[tokio::test]
    async fn execute_validates_form_defaults_against_their_choices() {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::cancelled(),
        });
        let tool = RequestUserInputTool::new(broker);

        let error = with_tool_execution_context(
            context(),
            tool.execute(json!({
                "kind": "form",
                "title": "Pick a target",
                "fields": [
                    {
                        "name": "target",
                        "label": "Target",
                        "type": "select",
                        "choices": ["web", "mobile-gateway"],
                        "defaultValue": "expo"
                    }
                ]
            })),
        )
        .await
        .expect_err("invalid default value should fail");

        assert!(error
            .to_string()
            .contains("must match one of the provided choices"));
    }

    #[tokio::test]
    async fn missing_run_context_is_rejected() {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::cancelled(),
        });
        let tool = RequestUserInputTool::new(broker);

        let error = with_tool_execution_context(
            ToolExecutionContext {
                run_id: None,
                ..context()
            },
            tool.execute(json!({
                "kind": "question",
                "prompt": "Continue?",
                "type": "boolean"
            })),
        )
        .await
        .expect_err("missing run context should fail");

        assert!(error.to_string().contains("active run context"));
    }

    #[test]
    fn text_fields_reject_choices() {
        let error = normalize_field(InputFieldArgs {
            name: "summary".to_owned(),
            label: "Summary".to_owned(),
            description: None,
            field_type: InputFieldType::Text,
            required: false,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            choices: vec![ChoiceInput::Value("unexpected".to_owned())],
            section: None,
            visible_when: None,
        })
        .expect_err("text fields should reject choices");

        assert!(error.to_string().contains("does not support choices"));
    }
}
