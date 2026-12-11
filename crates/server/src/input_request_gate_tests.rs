use std::time::Duration;

use serde_json::json;

use rushdino_agent::{
    InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind,
    InputRequestPayload, InputRequestResult, InputRequestSpec,
};

use super::InputRequestGate;

async fn wait_until_pending(gate: &InputRequestGate, request_id: &str) {
    for _ in 0..2000 {
        if gate.has_pending(request_id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("timed out waiting for pending input request '{request_id}'");
}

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
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(1));
    let request_gate = gate.clone();
    let request_id = "req-invalid-retry".to_owned();
    let waiter = tokio::spawn({
        let request_id = request_id.clone();
        async move {
            request_gate
                .request_input_as(
                    request_id,
                    "session-1",
                    "conversation-1",
                    Some("run-1"),
                    InputRequestPayload {
                        spec: request_spec(),
                    },
                )
                .await
        }
    });

    wait_until_pending(&gate, &request_id).await;
    let error = gate
        .resolve(
            &request_id,
            InputRequestResult::submitted(json!({"mode": "advanced"})),
        )
        .expect_err("visible required field should be enforced");
    assert!(error.to_string().contains("field 'details' is required"));
    assert!(gate.has_pending(&request_id));

    let submitted = InputRequestResult::submitted(json!({"mode": "simple"}));
    gate.resolve(&request_id, submitted.clone())
        .expect("valid retry should resolve request");
    assert!(!gate.has_pending(&request_id));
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
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(1));
    let mut spec = request_spec();
    spec.version = 7;

    let error = gate
        .request_input_as(
            "req-bad-schema".to_owned(),
            "session-1",
            "conversation-1",
            Some("run-1"),
            InputRequestPayload { spec },
        )
        .await
        .expect_err("unsupported schema should be rejected at admission");
    assert!(error
        .to_string()
        .contains("unsupported input schema version"));
    assert!(gate.list_pending().is_empty());
}

fn sample_spec() -> InputRequestSpec {
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: "Project details".to_owned(),
        description: Some("Tell me about the target".to_owned()),
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: "project_name".to_owned(),
            label: "Project name".to_owned(),
            description: Some("Used in the final summary".to_owned()),
            field_type: InputFieldType::Select,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: vec![
                InputFieldOption {
                    label: "RushDino".to_owned(),
                    value: "rushdino".to_owned(),
                },
                InputFieldOption {
                    label: "Gateway".to_owned(),
                    value: "gateway".to_owned(),
                },
            ],
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
}

#[tokio::test]
async fn request_is_delivered_and_resolves_with_submitted_values() {
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(1));
    let gate_clone = gate.clone();
    let waiter = tokio::spawn(async move {
        gate_clone
            .request_input_as(
                "req-submitted".into(),
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: sample_spec(),
                },
            )
            .await
    });

    wait_until_pending(&gate, "req-submitted").await;
    let request = gate
        .list_pending()
        .into_iter()
        .find(|entry| entry.request_id == "req-submitted")
        .expect("request should be pending");
    assert_eq!(request.session_id, "session-1");
    assert_eq!(request.conversation_id, "conv-1");
    assert_eq!(request.run_id.as_deref(), Some("run-1"));
    assert_eq!(request.payload.spec.fields.len(), 1);

    let resolution = InputRequestResult::submitted(json!({
        "project_name": "rushdino"
    }));
    let resolved = gate
        .resolve("req-submitted", resolution.clone())
        .expect("request should resolve");
    assert_eq!(resolved.request_id, "req-submitted");

    let result = waiter
        .await
        .expect("waiter should complete")
        .expect("request should succeed");
    assert_eq!(result, resolution);
}

#[tokio::test]
async fn request_times_out_when_unanswered() {
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_millis(50));
    let before = gate.live_revision();

    let result = gate
        .request_input_as(
            "req-timeout".into(),
            "session-1",
            "conv-1",
            Some("run-1"),
            InputRequestPayload {
                spec: sample_spec(),
            },
        )
        .await;

    assert!(result.is_err());
    let (after, pending) = gate.live_snapshot_for_conversation("conv-1");
    assert!(pending.is_empty());
    assert_eq!(
        after,
        before + 2,
        "publication and timeout cleanup both advance the cursor"
    );
}

#[tokio::test]
async fn resolve_returns_not_found_after_request_already_resolved() {
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(2));
    let request_gate = gate.clone();
    let waiter = tokio::spawn(async move {
        request_gate
            .request_input_as(
                "req-once".into(),
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: request_spec(),
                },
            )
            .await
    });

    wait_until_pending(&gate, "req-once").await;
    gate.resolve(
        "req-once",
        InputRequestResult::submitted(json!({"mode": "simple"})),
    )
    .expect("first resolve should succeed");
    waiter.await.expect("waiter").expect("result");

    let second = gate
        .resolve(
            "req-once",
            InputRequestResult::submitted(json!({"mode": "simple"})),
        )
        .expect_err("second resolve must fail with NotFound");
    assert!(second.to_string().contains("not found"), "{second}");
}

#[tokio::test]
async fn discard_for_run_cancels_remaining_pending_requests_after_concurrent_resolve() {
    let gate = InputRequestGate::for_tests_with_timeout(Duration::from_secs(2));
    let waiter_a = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_input_as(
                "req-a".into(),
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: request_spec(),
                },
            )
            .await
        }
    });
    let waiter_b = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_input_as(
                "req-b".into(),
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: request_spec(),
                },
            )
            .await
        }
    });
    let waiter_other = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_input_as(
                "req-other".into(),
                "session-1",
                "conv-1",
                Some("run-2"),
                InputRequestPayload {
                    spec: request_spec(),
                },
            )
            .await
        }
    });

    wait_until_pending(&gate, "req-a").await;
    wait_until_pending(&gate, "req-b").await;
    wait_until_pending(&gate, "req-other").await;

    let submitted = InputRequestResult::submitted(json!({"mode": "simple"}));
    gate.resolve("req-a", submitted.clone())
        .expect("concurrent operator resolution should succeed");
    assert_eq!(waiter_a.await.unwrap().unwrap(), submitted);

    gate.discard_for_run("run-1");
    assert_eq!(
        waiter_b.await.unwrap().unwrap(),
        InputRequestResult::cancelled()
    );
    assert!(
        gate.has_pending("req-other"),
        "requests belonging to other runs must remain pending"
    );
    gate.discard_for_run("run-2");
    let _ = waiter_other.await;
}
