use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::*;
use crate::{
    runtime_context::{with_tool_execution_context, ToolExecutionContext},
    system_broker::{InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker},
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
