use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::*;
use crate::{
    runtime_context::ToolExecutionContext,
    system_broker::{
        InputFieldType, InputRequest, InputRequestKind, InputRequestResult, UserInputBroker,
    },
    tool_contract::Tool,
};

struct MockBroker {
    last_request: Mutex<Option<InputRequest>>,
    response: InputRequestResult,
}

#[async_trait]
impl UserInputBroker for MockBroker {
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

    let output = tool
        .execute_with_context(
            &context(),
            json!({
                "kind": "question",
                "prompt": "Which project should I target?",
                "type": "select",
                "choices": ["rushdino", {"label": "Mobile Gateway", "value": "mobile-gateway"}],
                "required": true
            }),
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

    tool.execute_with_context(
        &context(),
        json!({
            "kind": "question",
            "prompt": prompt,
            "type": "radio",
            "choices": ["yes", "no"],
            "description": "final.md does not exist yet."
        }),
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

#[tokio::test]
async fn execute_validates_form_defaults_against_their_choices() {
    let broker = Arc::new(MockBroker {
        last_request: Mutex::new(None),
        response: InputRequestResult::cancelled(),
    });
    let tool = RequestUserInputTool::new(broker);

    let error = tool
        .execute_with_context(
            &context(),
            json!({
                "kind": "form",
                "title": "Pick a target",
                "fields": [
                    {
                        "name": "target",
                        "label": "Target",
                        "type": "select",
                        "choices": ["web", "mobile-gateway"],
                        "default_value": "expo"
                    }
                ]
            }),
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

    let error = tool
        .execute_with_context(
            &ToolExecutionContext {
                run_id: None,
                ..context()
            },
            json!({
                "kind": "question",
                "prompt": "Continue?",
                "type": "boolean"
            }),
        )
        .await
        .expect_err("missing run context should fail");

    assert!(error.to_string().contains("active run context"));
}

#[tokio::test]
async fn offered_and_execute_allow_desktop_and_deny_non_desktop_conversations() {
    let question = json!({
        "kind": "question",
        "prompt": "Continue?",
        "type": "boolean"
    });

    for (conv_id, desktop_turn, actor_id, operator_chat_id) in [
        ("desktop", false, "main", None),
        ("session-1", false, "main", None),
        ("desktop-peer:bot", true, "bot", Some("desktop-peer:bot")),
    ] {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::submitted(json!({"answer": true})),
        });
        let tool = RequestUserInputTool::new(broker);
        let ctx = ToolExecutionContext {
            actor_id: actor_id.to_owned(),
            desktop_turn,
            operator_chat_id: operator_chat_id.map(str::to_owned),
            conversation_id: Some(conv_id.to_owned()),
            ..context()
        };
        assert!(
            Tool::offered(&tool, &ctx),
            "expected {conv_id} to be offered"
        );
        tool.execute_with_context(&ctx, question.clone())
            .await
            .unwrap_or_else(|err| panic!("expected {conv_id} to succeed: {err}"));
    }

    for (conv_id, channel_group, channel_receipt_id) in [
        ("telegram-dm:123", false, None),
        ("group-abc", false, None),
        ("group:abc:main", false, None),
        ("channel-vip", false, None),
        ("routine:daily", false, None),
        ("desktop", true, None),
        ("desktop", false, Some("receipt-1")),
    ] {
        let broker = Arc::new(MockBroker {
            last_request: Mutex::new(None),
            response: InputRequestResult::cancelled(),
        });
        let tool = RequestUserInputTool::new(broker);
        let ctx = ToolExecutionContext {
            conversation_id: Some(conv_id.to_owned()),
            channel_group,
            channel_receipt_id: channel_receipt_id.map(str::to_owned),
            ..context()
        };
        assert!(
            !Tool::offered(&tool, &ctx),
            "expected {conv_id} (channel_group={channel_group}) not to be offered"
        );
        let err = tool
            .execute_with_context(&ctx, question.clone())
            .await
            .expect_err("non-desktop conversation should be rejected");
        assert!(
            err.to_string()
                .contains("request_user_input is only available in desktop conversations"),
            "unexpected error for {conv_id}: {err}"
        );
    }
}
