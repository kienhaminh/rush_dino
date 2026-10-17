use std::time::Duration;

use serde_json::json;

use rushdino_agent::{
    InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind,
    InputRequestPayload, InputRequestResult, InputRequestSpec,
};

use super::InputRequestGate;

fn request_spec() -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 2,
        kind: InputRequestKind::Form,
        title: "Target setup".to_owned(),
        description: None,
        submit_label: None,
        cancel_label: None,
        fields: vec![
            InputFieldSpec {
                name: "mode".to_owned(),
                label: "Mode".to_owned(),
                description: None,
                field_type: InputFieldType::Radio,
                required: true,
                placeholder: None,
                default_value: None,
                min: None,
                max: None,
                min_length: None,
                max_length: None,
                options: vec![
                    InputFieldOption {
                        label: "Simple".to_owned(),
                        value: "simple".to_owned(),
                    },
                    InputFieldOption {
                        label: "Advanced".to_owned(),
                        value: "advanced".to_owned(),
                    },
                ],
                section: None,
                visible_when: None,
            },
            InputFieldSpec {
                name: "details".to_owned(),
                label: "Advanced details".to_owned(),
                description: None,
                field_type: InputFieldType::Text,
                required: true,
                placeholder: None,
                default_value: None,
                min: None,
                max: None,
                min_length: None,
                max_length: None,
                options: Vec::new(),
                section: None,
                visible_when: Some(InputFieldCondition {
                    field: "mode".to_owned(),
                    equals: json!("advanced"),
                }),
            },
        ],
        sections: Vec::new(),
    }
}

#[tokio::test]
async fn invalid_submission_keeps_pending_request_for_a_valid_retry() {
    let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
    let mut input_rx = gate.register_session("session-1").await;
    let request_gate = gate.clone();
    let waiter = tokio::spawn(async move {
        request_gate
            .request_input(
                "session-1",
                "conversation-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: request_spec(),
                    approval: None,
                },
            )
            .await
    });

    let request = input_rx.recv().await.expect("request should be delivered");
    let error = gate
        .resolve(
            &request.request_id,
            InputRequestResult::submitted(json!({"mode": "advanced"})),
        )
        .await
        .expect_err("visible required field should be enforced");
    assert!(error.to_string().contains("field 'details' is required"));
    assert!(gate.has_pending(&request.request_id).await);

    let submitted = InputRequestResult::submitted(json!({"mode": "simple"}));
    gate.resolve(&request.request_id, submitted.clone())
        .await
        .expect("valid retry should resolve request");
    assert!(!gate.has_pending(&request.request_id).await);
    assert_eq!(
        waiter
            .await
            .expect("waiter should complete")
            .expect("input request should succeed"),
        submitted
    );
}

#[tokio::test]
async fn unsupported_schema_is_rejected_before_pending_request_is_created() {
    let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
    let mut spec = request_spec();
    spec.version = 7;

    let error = gate
        .request_input(
            "session-1",
            "conversation-1",
            Some("run-1"),
            InputRequestPayload {
                spec,
                approval: None,
            },
        )
        .await
        .expect_err("unsupported schema should be rejected at admission");
    assert!(error
        .to_string()
        .contains("unsupported input schema version"));
    assert!(gate.list_pending().await.is_empty());
}
