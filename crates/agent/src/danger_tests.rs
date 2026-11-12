use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};

use super::{Guard, GuardPolicy};
use crate::system_broker::{
    InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, SystemBroker,
};

struct NoChat;

#[async_trait]
impl SystemBroker for NoChat {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }

    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        panic!("no chat may be contacted")
    }
}

#[tokio::test]
async fn cli_reads_skip_review_but_mutations_and_shell_effects_do_not() {
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(1)),
    );
    for command in [
        "rushdino task list; rushdino workflow list --json; rushdino workflow run list --json",
        "rushdino task get --id task_123",
        "rushdino run get --id run_123",
        "rushdino run wait --id run_123 --until terminal --timeout-ms 60000",
        "rushdino project get --project-id p1 --json",
        "rushdino sessions search 'release notes' --limit 5 --json",
        "rushdino skill get workflow-orchestration --json",
        "rushdino workflow create --help",
        "rushdino task delete --help",
    ] {
        assert!(
            guard
                .authorize_with_policy(
                    GuardPolicy::AutoReview { task: None },
                    "main",
                    None,
                    command,
                    None
                )
                .await
                .is_ok(),
            "read needs review: {command}"
        );
    }
    for command in [
        "rushdino task delete --id task_123 --expected-version 0 --request-id delete-task",
        "rushdino task list; rushdino workflow delete w1 --json",
        "rushdino task list > tasks.json",
        "rushdino task list --project-id $(touch /tmp/changed)",
        "rushdino task get --args-json '{\"id\":\"task_123\"}'",
        "rushdino run wait --id run_123 --timeout-ms 60001",
        "RUSHDINO_HOST=elsewhere rushdino task list",
        "rushdino agent inbox --json",
        "rushdino updates check",
        "rushdino repo diff --dir /workspace",
        "rushdino task list --delete",
        "rushdino run start --message hello --help=false",
        "rushdino workflow run cancel r1 --json",
    ] {
        assert!(
            matches!(
                guard
                    .authorize_with_policy(
                        GuardPolicy::AutoReview { task: None },
                        "main",
                        None,
                        command,
                        None
                    )
                    .await,
                Err(AppError::Refused {
                    code: super::REVIEW_FAILED,
                    ..
                })
            ),
            "effect skipped review: {command}"
        );
    }
}

#[tokio::test]
async fn global_review_tracks_operator_setting_and_requires_trusted_task() {
    let enabled = Arc::new(AtomicU8::new(0));
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        false,
        None,
        enabled.clone(),
    );
    let authorize = || {
        guard.authorize_with_policy(
            GuardPolicy::from_snapshot(guard.policy(), None),
            "main",
            None,
            "rm -rf folder",
            None,
        )
    };
    assert!(matches!(authorize().await, Err(AppError::Agent(_))));
    enabled.store(1, Ordering::SeqCst);
    assert!(matches!(
        authorize().await,
        Err(AppError::Refused {
            code: super::REVIEW_FAILED,
            ..
        })
    ));
    assert!(matches!(
        guard
            .authorize_with_policy(
                GuardPolicy::AutoReview {
                    task: Some("remove folder")
                },
                "main",
                None,
                "rm -rf folder",
                None,
            )
            .await,
        Err(AppError::Refused {
            code: super::REVIEW_FAILED,
            ..
        })
    ));
    assert!(guard
        .authorize_with_policy(
            GuardPolicy::AutoReview { task: None },
            "main",
            None,
            "ls",
            None
        )
        .await
        .is_ok());
    assert!(guard
        .authorize_with_policy(GuardPolicy::FullAccess, "main", None, "rm -rf folder", None)
        .await
        .is_ok());
    enabled.store(0, Ordering::SeqCst);
    assert!(matches!(authorize().await, Err(AppError::Agent(_))));
}

#[tokio::test]
async fn standard_risky_command_without_chat_keeps_its_existing_error() {
    let guard = Guard::new(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        false,
    );
    let error = guard
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "rm -rf folder", None)
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::Agent(message) if message.contains("no chat")));
}

#[tokio::test]
async fn non_plain_unflagged_commands_use_review_and_never_claim_the_user_decided() {
    use super::{Chat, REVIEW_REJECTED};
    use axum::{http::header, routing::post, Json, Router};
    use rushdino_common::jev::JevClient;
    use serde_json::Value;

    let root = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&root.path().join("review.db"))
        .await
        .unwrap();
    for (response, expected) in [
        (
            r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"low","confidence":1.0,"probabilities":{"low":1.0,"medium":0.0,"high":0.0,"critical":0.0}},"authorization":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"unknown":0.0,"low":0.0,"medium":0.0,"high":1.0}},"effects_clear":{"type":"noul","noul":1.0},"scope_match":{"type":"noul","noul":1.0},"action_reference":{"type":"choice","choice":"current_request","confidence":1.0,"probabilities":{"current_request":1.0,"latest_visible_action":0.0,"previous_denied_action":0.0,"unknown":0.0}}}}"#,
            "allow",
        ),
        (
            r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"low":0.0,"medium":0.0,"high":1.0,"critical":0.0}},"authorization":{"type":"choice","choice":"low","confidence":1.0,"probabilities":{"unknown":0.0,"low":1.0,"medium":0.0,"high":0.0}},"effects_clear":{"type":"noul","noul":1.0},"scope_match":{"type":"noul","noul":1.0},"action_reference":{"type":"choice","choice":"current_request","confidence":1.0,"probabilities":{"current_request":1.0,"latest_visible_action":0.0,"previous_denied_action":0.0,"unknown":0.0}}}}"#,
            "deny",
        ),
        ("invalid", "unavailable"),
    ] {
        let response = response.to_owned();
        let app = Router::new().route(
            "/v1/systemone",
            post(move |Json(_): Json<Value>| {
                let response = response.clone();
                async move { ([(header::CONTENT_TYPE, "application/json")], response) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let jev = JevClient::with_endpoint("test-key", format!("{base_url}/systemone")).unwrap();
        let reviewer = Arc::new(crate::approval_review::Reviewer::new(
            Some(Arc::new(jev)),
            Vec::new(),
            pool.clone(),
        ));
        let guard = Guard::new_with_reviewer_and_policy(
            Arc::new(NoChat),
            None,
            Vec::new(),
            PathBuf::from("/tmp"),
            true,
            Some(reviewer),
            Arc::new(AtomicU8::new(1)),
        );
        let chat = Chat {
            session_id: "s".into(),
            conversation_id: "c".into(),
            run_id: Some("r".into()),
        };
        let result = guard
            .authorize_with_policy(
                GuardPolicy::AutoReview {
                    task: Some("remove generated files"),
                },
                "main",
                Some(&chat),
                "cargo test",
                None,
            )
            .await;
        match expected {
            "allow" => assert!(result.is_ok()),
            "deny" => assert!(
                matches!(result, Err(AppError::Refused { code: REVIEW_REJECTED, message, .. }) if message.contains("stronger operator authorization"))
            ),
            _ => assert!(matches!(
                result,
                Err(AppError::Refused {
                    code: super::REVIEW_FAILED,
                    ..
                })
            )),
        }
        server.abort();
    }
}

#[tokio::test]
async fn uncertain_review_waits_for_human_and_uses_the_exact_resolved_action() {
    use super::Chat;
    use axum::{http::header, routing::post, Json, Router};
    use rushdino_common::jev::JevClient;
    use serde_json::{json, Value};
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::{mpsc, oneshot};

    struct ApprovalBroker(
        mpsc::UnboundedSender<(InputRequest, oneshot::Sender<InputRequestResult>)>,
    );
    #[async_trait]
    impl SystemBroker for ApprovalBroker {
        async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
            unreachable!()
        }
        async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
            unreachable!()
        }
        async fn request_shell_approval(
            &self,
            request: InputRequest,
        ) -> Result<InputRequestResult> {
            crate::input_validation::validate_input_spec(&request.payload.spec)?;
            let (tx, rx) = oneshot::channel();
            self.0.send((request, tx)).unwrap();
            Ok(rx.await.unwrap())
        }
    }
    let root = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&root.path().join("review.db"))
        .await
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let captured_calls = calls.clone();
    let app = Router::new().route("/v1/systemone", post(move |Json(_): Json<Value>| {
        let calls = captured_calls.clone();
        async move { calls.fetch_add(1, Ordering::SeqCst); ([(header::CONTENT_TYPE, "application/json")], r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"medium","confidence":1.0,"probabilities":{"low":0.0,"medium":1.0,"high":0.0,"critical":0.0}},"authorization":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"unknown":0.0,"low":0.0,"medium":0.0,"high":1.0}},"effects_clear":{"type":"noul","noul":0.95},"scope_match":{"type":"noul","noul":0.65},"action_reference":{"type":"choice","choice":"current_request","confidence":1.0,"probabilities":{"current_request":1.0,"latest_visible_action":0.0,"previous_denied_action":0.0,"unknown":0.0}}}}"#) }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let jev = JevClient::with_endpoint(
        "test-key",
        format!("http://{}/v1/systemone", listener.local_addr().unwrap()),
    )
    .unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let guard = Guard::new_with_reviewer(
        Arc::new(ApprovalBroker(tx)),
        None,
        Vec::new(),
        root.path().to_path_buf(),
        true,
        Some(Arc::new(crate::approval_review::Reviewer::new(
            Some(Arc::new(jev)),
            Vec::new(),
            pool,
        ))),
    );
    let command = format!("cargo test #{}", "x".repeat(1500));
    for (index, answer) in [Some("allow"), Some("deny"), None].into_iter().enumerate() {
        let guard = guard.clone();
        let command_copy = command.clone();
        let cwd = root.path().to_path_buf();
        let work = tokio::spawn(async move {
            let chat = Chat {
                session_id: "s".into(),
                conversation_id: "c".into(),
                run_id: None,
            };
            guard
                .authorize_launch(
                    GuardPolicy::AutoReview {
                        task: Some("run these tests"),
                    },
                    "main",
                    Some(&chat),
                    &command_copy,
                    Some(&cwd),
                    Some(&cwd),
                    None,
                )
                .await
        });
        let (question, reply) = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(!work.is_finished());
        let mut legacy = serde_json::to_value(&question.payload).unwrap();
        legacy.as_object_mut().unwrap().remove("approval");
        let legacy: crate::system_broker::InputRequestPayload =
            serde_json::from_value(legacy).unwrap();
        assert!(legacy.approval.is_none());
        let detail = question.payload.approval.unwrap();
        assert_eq!(detail.command, command);
        assert_eq!(detail.cwd, root.path().to_str().unwrap());
        let result = answer
            .map(|value| InputRequestResult::submitted(json!({"decision":value})))
            .unwrap_or_else(InputRequestResult::cancelled);
        reply.send(result).unwrap();
        let result = work.await.unwrap();
        if answer == Some("allow") {
            assert!(result.is_ok());
        } else {
            assert!(matches!(
                result,
                Err(AppError::Refused {
                    code: super::APPROVAL_REJECTED,
                    ..
                })
            ));
        }
        assert_eq!(calls.load(Ordering::SeqCst), index + 1);
    }
    let no_chat = guard
        .authorize_launch(
            GuardPolicy::AutoReview {
                task: Some("run these tests"),
            },
            "main",
            None,
            &command,
            Some(root.path()),
            Some(root.path()),
            None,
        )
        .await;
    assert!(matches!(no_chat, Err(AppError::Agent(message)) if message.contains("no chat")));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert!(rx.try_recv().is_err());
    server.abort();
}
