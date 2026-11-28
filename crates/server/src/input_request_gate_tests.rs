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
    assert!(request.payload.approval.is_none());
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

#[tokio::test]
async fn approval_remains_pending_past_question_timeout_and_can_be_resolved() {
    let gate = InputRequestGate::with_timeout(Duration::from_millis(30));
    let mut input_rx = gate.register_session("session-1").await;
    let request_gate = gate.clone();
    let waiter = tokio::spawn(async move {
        request_gate
            .request_approval_as(
                "approval-1".to_owned(),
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

    let request = input_rx.recv().await.expect("approval should be delivered");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiter.is_finished());
    assert!(gate.has_pending(&request.request_id).await);
    let result = InputRequestResult::cancelled();
    gate.resolve(&request.request_id, result.clone())
        .await
        .unwrap();
    assert_eq!(waiter.await.unwrap().unwrap(), result);
    assert!(!gate.has_pending(&request.request_id).await);
}

#[tokio::test]
async fn cancelling_approval_waiter_removes_pending_request() {
    let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
    let mut input_rx = gate.register_session("session-1").await;
    let request_gate = gate.clone();
    let waiter = tokio::spawn(async move {
        request_gate
            .request_approval_as(
                "approval-1".to_owned(),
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

    let request = input_rx.recv().await.expect("approval should be delivered");
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    assert!(!gate.has_pending(&request.request_id).await);
}

#[tokio::test]
async fn durable_approval_survives_gate_restart_and_decision_is_claimed_once() {
    use rushdino_agent::approval_checkpoint::{self, ApprovalCheckpointStore};
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO runtime_runs (id, kind, state, title, provider, model, created_at, updated_at) VALUES ('run-1', 'assistant', 'awaiting_input', 'test', 'test', 'test', 'now', 'now')")
        .execute(&*pool).await.unwrap();
    let gate = InputRequestGate::with_durable_store(pool.clone());
    let mut rx = gate.register_session("session-1").await;
    let worker = tokio::spawn(async move {
        approval_checkpoint::scope(
            json!({"turn": 7}),
            gate.request_approval_as(
                "approval-1".into(),
                "session-1",
                "conversation-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: request_spec(),
                    approval: None,
                },
            ),
        )
        .await
    });
    let request = rx.recv().await.unwrap();
    assert_eq!(request.request_id, "approval-1");
    worker.abort();
    let _ = worker.await;

    let restarted = InputRequestGate::with_durable_store(pool.clone());
    assert_eq!(restarted.list_pending().await.len(), 1);
    let answer = InputRequestResult::submitted(json!({"mode": "simple"}));
    restarted
        .resolve("approval-1", answer.clone())
        .await
        .unwrap();
    assert!(restarted
        .resolve("approval-1", answer.clone())
        .await
        .is_err());
    assert!(restarted.list_pending().await.is_empty());
    let store = ApprovalCheckpointStore::new(pool.clone());
    let claimed = store.claim("approval-1").await.unwrap().unwrap();
    assert_eq!(claimed.checkpoint, json!({"turn": 7}));
    assert_eq!(claimed.answer, answer);
    assert!(store.claim("approval-1").await.unwrap().is_none());

    let mut second = request;
    second.request_id = "approval-2".into();
    store.publish(&second, &json!({"turn": 8})).await.unwrap();
    assert!(store.answer("approval-2", &answer).await.unwrap());
    sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id='run-1'")
        .execute(&*pool)
        .await
        .unwrap();
    assert!(store.claim("approval-2").await.unwrap().is_none());

    sqlx::query("UPDATE runtime_runs SET abort_requested=0 WHERE id='run-1'")
        .execute(&*pool)
        .await
        .unwrap();
    let mut third = second;
    third.request_id = "approval-3".into();
    third.payload.spec.fields.truncate(1);
    third.payload.spec.fields[0].name = "decision".into();
    third.payload.spec.fields[0].options = vec![InputFieldOption {
        label: "Allow".into(),
        value: "allow".into(),
    }];
    third.payload.spec.description = Some("Review the action".into());
    third.payload.approval = Some(rushdino_agent::system_broker::ShellApprovalDetails {
        command: "delete exact target".into(),
        cwd: "/tmp/work".into(),
        summary: None,
    });
    store.publish(&third, &json!({"turn": 9})).await.unwrap();
    let allow = InputRequestResult::submitted(json!({"decision":"allow"}));
    assert!(restarted
        .resolve("approval-3", allow.clone())
        .await
        .is_err());
    assert!(restarted.has_pending("approval-3").await);
    restarted
        .resolve_with_displayed_command("approval-3", allow.clone(), Some("delete exact target"))
        .await
        .unwrap();
    let mut changed_action = third.payload.clone();
    changed_action.approval.as_mut().unwrap().command = "delete another target".into();
    let mismatch = approval_checkpoint::scope(
        json!({"resume_request":third}),
        restarted.request_approval_as(
            "ignored".into(),
            "session-1",
            "conversation-1",
            Some("run-1"),
            changed_action,
        ),
    )
    .await;
    assert!(mismatch.is_err());
    let resumed = approval_checkpoint::scope(
        json!({"resume_request":third}),
        restarted.request_approval_as(
            "ignored".into(),
            "session-1",
            "conversation-1",
            Some("run-1"),
            third.payload.clone(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(resumed.status, allow.status);
    assert_eq!(resumed.values, allow.values);
    assert!(store.claim("approval-3").await.unwrap().is_none());

    let mut old = third.clone();
    old.request_id = "approval-old".into();
    store.publish(&old, &json!({"turn":10})).await.unwrap();
    assert!(store.answer("approval-old", &allow).await.unwrap());
    let rejected = approval_checkpoint::scope(
        json!({"resume_request":old}),
        restarted.request_approval_as(
            "ignored".into(),
            "session-1",
            "conversation-1",
            Some("run-1"),
            old.payload.clone(),
        ),
    )
    .await;
    assert!(rejected.is_err());
    assert!(store
        .answer_for_request("approval-old")
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn approval_requires_exact_display_confirmation_when_legacy_description_omits_action() {
    use rushdino_agent::system_broker::ShellApprovalDetails;
    let gate = InputRequestGate::with_timeout(Duration::from_secs(2));
    let mut rx = gate.register_session("session").await;
    let command = format!("cargo test #{}", "x".repeat(1200));
    let cwd = "/tmp/work";
    let mut spec = request_spec();
    spec.fields.truncate(1);
    spec.fields[0].name = "decision".into();
    spec.fields[0].options = vec![
        InputFieldOption {
            label: "Allow".into(),
            value: "allow".into(),
        },
        InputFieldOption {
            label: "Deny".into(),
            value: "deny".into(),
        },
    ];
    spec.description = Some("Review the full action".into());
    let payload = InputRequestPayload {
        spec: spec.clone(),
        approval: Some(ShellApprovalDetails {
            command: command.clone(),
            cwd: cwd.into(),
            summary: None,
        }),
    };
    let worker = tokio::spawn({
        let gate = gate.clone();
        let payload = payload.clone();
        async move {
            gate.request_approval_as("long".into(), "session", "conversation", None, payload)
                .await
        }
    });
    rx.recv().await.unwrap();
    let allow = InputRequestResult::submitted(json!({"decision":"allow"}));
    assert!(gate.resolve("long", allow.clone()).await.is_err());
    assert!(gate
        .resolve_with_displayed_command("long", allow.clone(), Some("stale"))
        .await
        .is_err());
    assert!(gate.has_pending("long").await);
    gate.resolve_with_displayed_command("long", allow.clone(), Some(&command))
        .await
        .unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), allow);

    let short_command = "cargo test";
    let mut missing_cwd = spec.clone();
    missing_cwd.description = Some(short_command.into());
    let incomplete = InputRequestPayload {
        spec: missing_cwd,
        approval: Some(ShellApprovalDetails {
            command: short_command.into(),
            cwd: cwd.into(),
            summary: None,
        }),
    };
    let worker = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_approval_as(
                "missing-cwd".into(),
                "session",
                "conversation",
                None,
                incomplete,
            )
            .await
        }
    });
    rx.recv().await.unwrap();
    assert!(gate.resolve("missing-cwd", allow.clone()).await.is_err());
    assert!(gate.has_pending("missing-cwd").await);
    gate.resolve_with_displayed_command("missing-cwd", allow.clone(), Some(short_command))
        .await
        .unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), allow);

    spec.description = Some(format!("{short_command}\nWorking directory: {cwd}"));
    let short = InputRequestPayload {
        spec,
        approval: Some(ShellApprovalDetails {
            command: short_command.into(),
            cwd: cwd.into(),
            summary: None,
        }),
    };
    let worker = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_approval_as("legacy".into(), "session", "conversation", None, short)
                .await
        }
    });
    rx.recv().await.unwrap();
    gate.resolve("legacy", allow.clone()).await.unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), allow);

    let worker = tokio::spawn({
        let gate = gate.clone();
        let payload = payload.clone();
        async move {
            gate.request_approval_as(
                "explicit-deny".into(),
                "session",
                "conversation",
                None,
                payload,
            )
            .await
        }
    });
    rx.recv().await.unwrap();
    let rejected = InputRequestResult::submitted(json!({"decision":"deny"}));
    gate.resolve("explicit-deny", rejected.clone())
        .await
        .unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), rejected);

    let worker = tokio::spawn({
        let gate = gate.clone();
        async move {
            gate.request_approval_as("deny".into(), "session", "conversation", None, payload)
                .await
        }
    });
    rx.recv().await.unwrap();
    let deny = InputRequestResult::cancelled();
    gate.resolve("deny", deny.clone()).await.unwrap();
    assert_eq!(worker.await.unwrap().unwrap(), deny);
}

#[tokio::test]
async fn legacy_durable_shell_approval_recovers_full_action_and_fails_closed_without_it() {
    use rushdino_agent::approval_checkpoint::{self, ApprovalCheckpointStore};
    use std::sync::Arc;
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("legacy.db"))
            .await
            .unwrap(),
    );
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,title,provider,model,created_at,updated_at) VALUES ('run-legacy','assistant','awaiting_input','test','test','test','now','now')").execute(&*pool).await.unwrap();
    let mut spec = request_spec();
    spec.fields.truncate(1);
    spec.fields[0].name = "decision".into();
    spec.fields[0].options = vec![
        InputFieldOption {
            label: "Allow".into(),
            value: "allow".into(),
        },
        InputFieldOption {
            label: "Deny".into(),
            value: "deny".into(),
        },
    ];
    let command = format!("remove {}", "x".repeat(1100));
    spec.description = Some(command.chars().take(600).collect());
    let request = rushdino_agent::InputRequest {
        request_id: "legacy".into(),
        session_id: "session".into(),
        conversation_id: "desktop".into(),
        run_id: Some("run-legacy".into()),
        payload: InputRequestPayload {
            spec,
            approval: None,
        },
        created_at: "now".into(),
    };
    let store = ApprovalCheckpointStore::new(pool.clone());
    let checkpoint = json!({"launch":{"command":"stale parent action","cwd":"/tmp/old","workspace":"/tmp/old","scope":"old fence"}, "active_call":"child", "react":{"children":{"child":{"launch":{"command":command,"cwd":"/tmp/saved","workspace":"/tmp/saved","scope":"fence"}}}}});
    store.publish(&request, &checkpoint).await.unwrap();
    let gate = InputRequestGate::with_durable_store(pool.clone());
    let pending = gate.list_pending().await;
    let approval = pending[0].payload.approval.as_ref().unwrap();
    assert_eq!(approval.command, command);
    assert_eq!(approval.cwd, "/tmp/saved");
    let allow = InputRequestResult::submitted(json!({"decision":"allow"}));
    assert!(gate.resolve("legacy", allow.clone()).await.is_err());
    assert!(gate.has_pending("legacy").await);
    gate.resolve_with_displayed_command("legacy", allow.clone(), Some(&command))
        .await
        .unwrap();
    let mut legacy_session = request.clone();
    legacy_session.request_id = "legacy-session".into();
    legacy_session.payload.spec.fields[0]
        .options
        .push(InputFieldOption {
            label: "Allow for this session".into(),
            value: "allow_session".into(),
        });
    store.publish(&legacy_session, &checkpoint).await.unwrap();
    let gate_session = InputRequestGate::with_durable_store(pool.clone());
    let allow_session = InputRequestResult::submitted(json!({"decision":"allow_session"}));
    assert!(gate_session
        .resolve("legacy-session", allow_session.clone())
        .await
        .is_err());
    gate_session
        .resolve_with_displayed_command("legacy-session", allow_session, Some(&command))
        .await
        .unwrap();
    let (_, recovered) = store.for_run("run-legacy").await.unwrap().unwrap();
    let restarted = InputRequestGate::with_durable_store(pool.clone());
    let answer = approval_checkpoint::scope(
        json!({"resume_request":recovered}),
        restarted.request_approval_as(
            "ignored".into(),
            "session",
            "desktop",
            Some("run-legacy"),
            recovered.payload.clone(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(answer.values, allow.values);

    let mut missing = request.clone();
    missing.request_id = "missing".into();
    store
        .publish(&missing, &json!({"launch":{"cwd":"/tmp/saved"}}))
        .await
        .unwrap();
    let pending = restarted.list_pending().await;
    assert_eq!(pending.len(), 1);
    assert!(restarted
        .resolve_with_displayed_command("missing", allow.clone(), Some(&command))
        .await
        .is_err());
    assert!(restarted.has_pending("missing").await);
    restarted
        .resolve("missing", InputRequestResult::cancelled())
        .await
        .unwrap();

    let mut old_answer = request;
    old_answer.request_id = "old-answer".into();
    store.publish(&old_answer, &checkpoint).await.unwrap();
    assert!(store.answer("old-answer", &allow).await.unwrap());
    // ADR 0093 retains sibling approvals; resume this request, not the first open sibling.
    let recovered = store
        .open_approvals("run-legacy")
        .await
        .unwrap()
        .into_iter()
        .find(|approval| approval.request.request_id == "old-answer")
        .unwrap()
        .request;
    let result = approval_checkpoint::scope(
        json!({"resume_request":recovered}),
        restarted.request_approval_as(
            "ignored".into(),
            "session",
            "desktop",
            Some("run-legacy"),
            recovered.payload.clone(),
        ),
    )
    .await;
    assert!(result.is_err());
    assert!(store
        .answer_for_request("old-answer")
        .await
        .unwrap()
        .is_some());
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
    let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
    let mut rx = gate.register_session("session-1").await;

    let gate_clone = gate.clone();
    let waiter = tokio::spawn(async move {
        gate_clone
            .request_input(
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: sample_spec(),
                    approval: None,
                },
            )
            .await
    });

    let request = rx.recv().await.expect("request should be emitted");
    assert_eq!(request.session_id, "session-1");
    assert_eq!(request.conversation_id, "conv-1");
    assert_eq!(request.run_id.as_deref(), Some("run-1"));
    assert_eq!(request.payload.spec.fields.len(), 1);

    let resolution = InputRequestResult::submitted(json!({
        "project_name": "rushdino"
    }));
    let resolved = gate
        .resolve(&request.request_id, resolution.clone())
        .await
        .expect("request should resolve");
    assert_eq!(resolved.request_id, request.request_id);

    let result = waiter
        .await
        .expect("waiter should complete")
        .expect("request should succeed");
    assert_eq!(result, resolution);
}

#[tokio::test]
async fn request_survives_session_unregister_for_reload_recovery() {
    let gate = InputRequestGate::with_timeout(Duration::from_secs(1));
    let mut rx = gate.register_session("session-1").await;

    let gate_clone = gate.clone();
    let waiter = tokio::spawn(async move {
        gate_clone
            .request_input(
                "session-1",
                "conv-1",
                Some("run-1"),
                InputRequestPayload {
                    spec: sample_spec(),
                    approval: None,
                },
            )
            .await
    });

    let request = rx.recv().await.expect("request should be emitted");
    gate.unregister_session("session-1").await;

    assert!(gate.has_pending(&request.request_id).await);

    let result = InputRequestResult::cancelled();
    gate.resolve(&request.request_id, result.clone())
        .await
        .expect("reload recovery should still resolve");

    let waited = waiter
        .await
        .expect("waiter should complete")
        .expect("request should succeed");
    assert_eq!(waited, result);
}

#[tokio::test]
async fn request_times_out_when_unanswered() {
    let gate = InputRequestGate::with_timeout(Duration::from_millis(50));
    let before = gate.live_revision();

    let result = gate
        .request_input(
            "session-1",
            "conv-1",
            Some("run-1"),
            InputRequestPayload {
                spec: sample_spec(),
                approval: None,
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
