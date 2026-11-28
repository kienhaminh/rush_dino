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
async fn routine_commands_and_safe_cli_skip_review_while_dangerous_and_substituted_commands_do_not() {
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
        "rushdino status; rushdino session list --json",
        "rushdino run get --id run_123",
        "rushdino run wait --id run_123 --until terminal --timeout-ms 60000",
        "rushdino sessions search 'release notes' --limit 5 --json",
        "rushdino skill get agent-cli --json",
        "rushdino agent create --new --name paper-raptor --anti-jobs 'a; b' --prompt 'c; d' --json",
        "rushdino agent delete researcher --json",
        "rushdino skill remove bad-skill",
        "rushdino config set security.permission_policy full_access",
        "rushdino task create --title 'Fix bug' --agent scout --json",
        "cargo test",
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
            "routine command should skip review: {command}"
        );
    }
    for command in [
        "rushdino status; rm -rf build",
        "rushdino reset",
        "rushdino uninstall",
        "sudo ls",
        "rm -rf build",
        "git push --force origin main",
        "rushdino run get --id $(touch /tmp/changed)",
        "echo $(cat /etc/passwd)",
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
            "dangerous/substituted command skipped review: {command}"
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
async fn flagged_commands_under_auto_review_use_review_and_never_claim_the_user_decided() {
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
            r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"low","confidence":1.0,"probabilities":{"low":1.0,"medium":0.0,"high":0.0,"critical":0.0}},"authorization":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"unknown":0.0,"low":0.0,"medium":0.0,"high":1.0}},"effects_clear":{"type":"noul","noul":1.0},"scope_match":{"type":"noul","noul":1.0}}}"#,
            "allow",
        ),
        (
            r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"low":0.0,"medium":0.0,"high":1.0,"critical":0.0}},"authorization":{"type":"choice","choice":"low","confidence":1.0,"probabilities":{"unknown":0.0,"low":1.0,"medium":0.0,"high":0.0}},"effects_clear":{"type":"noul","noul":1.0},"scope_match":{"type":"noul","noul":1.0}}}"#,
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
                "rm -rf target/tmp",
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
        async move { calls.fetch_add(1, Ordering::SeqCst); ([(header::CONTENT_TYPE, "application/json")], r#"{"model":"jev-test","answers":{"risk":{"type":"choice","choice":"medium","confidence":1.0,"probabilities":{"low":0.0,"medium":1.0,"high":0.0,"critical":0.0}},"authorization":{"type":"choice","choice":"high","confidence":1.0,"probabilities":{"unknown":0.0,"low":0.0,"medium":0.0,"high":1.0}},"effects_clear":{"type":"noul","noul":0.95},"scope_match":{"type":"noul","noul":0.65}}}"#) }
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
    let command = format!("rm -rf /tmp/outside-build #{}", "x".repeat(1500));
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

#[tokio::test]
async fn approve_oversight_requires_confirmation_for_mutations_under_standard_and_auto_review() {
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(0)),
    );
    // Plain read-only commands still run cleanly.
    assert!(guard
        .authorize_launch_with_oversight(
            GuardPolicy::Standard,
            "careful",
            None,
            "ls",
            None,
            None,
            None,
            true,
        )
        .await
        .is_ok());
    // Any non-plain command waits for the user (NoChat fails with "no chat").
    for policy in [GuardPolicy::Standard, GuardPolicy::AutoReview { task: Some("write note") }] {
        let err = guard
            .authorize_launch_with_oversight(
                policy,
                "careful",
                None,
                "touch notes.txt",
                None,
                None,
                None,
                true,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Agent(ref msg) if msg.contains("no chat")), "{err:?}");
    }
    // FullAccess removes shell checks even with strict_approve.
    assert!(guard
        .authorize_launch_with_oversight(
            GuardPolicy::FullAccess,
            "careful",
            None,
            "touch notes.txt",
            None,
            None,
            None,
            true,
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn approve_oversight_gates_mutating_file_and_mcp_actions() {
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(0)),
    );
    // Review / HandOver oversight allow file edits & MCP calls without prompt.
    assert!(guard
        .authorize_tool_action(
            None,
            "worker",
            Some(crate::agent_manager::OversightLevel::Review),
            "write notes.md",
            "writes a file",
        )
        .await
        .is_ok());
    // Approve oversight requires operator confirmation (without a chat it refuses).
    let err = guard
        .authorize_tool_action(
            None,
            "worker",
            Some(crate::agent_manager::OversightLevel::Approve),
            "mcp github__create_issue",
            "calls an external MCP tool",
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::Agent(ref msg) if msg.contains("no chat")),
        "{err:?}"
    );
    // FullAccess removes per-bot tool gating.
    let full_access = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(2)),
    );
    assert!(full_access
        .authorize_tool_action(
            None,
            "worker",
            Some(crate::agent_manager::OversightLevel::Approve),
            "edit lib.rs",
            "edits a file",
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn operator_sandbox_off_keeps_danger_judgment_while_host_unfenced_asks_on_routine_commands() {
    let switch = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let guard = Guard::new_with_switches(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(0)),
        switch.clone(),
    );
    let standard = |command: &'static str| {
        let guard = guard.clone();
        async move {
            guard
                .authorize_with_policy(GuardPolicy::Standard, "main", None, command, None)
                .await
        }
    };
    assert!(standard("cargo test").await.is_ok(), "fenced: runs unasked");
    assert!(standard("cat Cargo.toml").await.is_ok());
    // When the operator turns Sandbox OFF on a fence-capable host, routine commands still run
    // unasked, while dangerous commands still ask / fail without chat.
    switch.store(false, Ordering::SeqCst);
    assert!(
        standard("cargo test").await.is_ok(),
        "operator sandbox off: routine commands still run unasked"
    );
    assert!(
        standard("cat Cargo.toml").await.is_ok(),
        "operator sandbox off: routine file reads still run unasked"
    );
    assert!(
        standard("sudo ls").await.is_err(),
        "operator sandbox off: dangerous command still asks"
    );
    assert!(standard("ls").await.is_ok());

    // Host without any OS fence (`sandbox = false`) remains strict fail-safe.
    let unfenced_host = Guard::new_with_switches(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        false,
        None,
        Arc::new(AtomicU8::new(0)),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    assert!(unfenced_host
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "cargo test", None)
        .await
        .is_err());
    assert!(unfenced_host
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "cat Cargo.toml", None)
        .await
        .is_err());
    assert!(unfenced_host
        .authorize_with_policy(GuardPolicy::Standard, "main", None, "ls", None)
        .await
        .is_ok());
}

struct SessionAllowChat {
    asks: Arc<std::sync::atomic::AtomicUsize>,
    decision: &'static str,
}

#[async_trait]
impl SystemBroker for SessionAllowChat {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        unreachable!()
    }

    async fn request_user_input(&self, req: InputRequest) -> Result<InputRequestResult> {
        self.asks.fetch_add(1, Ordering::SeqCst);
        let conversation = req.conversation_id;
        Ok(InputRequestResult::submitted(serde_json::json!({
            "decision": self.decision,
            "conversation": conversation,
        })))
    }
}

#[tokio::test]
async fn allow_session_grants_repeated_risky_commands_until_reset() {
    let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(SessionAllowChat {
            asks: asks.clone(),
            decision: "allow_session",
        }),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(0)),
    );
    let chat1 = super::Chat {
        session_id: "sess-1".to_owned(),
        conversation_id: "conv-1".to_owned(),
        run_id: None,
    };
    let chat2 = super::Chat {
        session_id: "sess-2".to_owned(),
        conversation_id: "conv-2".to_owned(),
        run_id: None,
    };
    guard
        .authorize_with_policy(
            GuardPolicy::Standard,
            "scout",
            Some(&chat1),
            "rm -rf /tmp/outside-1",
            None,
        )
        .await
        .unwrap();
    guard
        .authorize_with_policy(
            GuardPolicy::Standard,
            "scout",
            Some(&chat1),
            "rm -rf /tmp/outside-2",
            None,
        )
        .await
        .unwrap();
    assert_eq!(asks.load(Ordering::SeqCst), 1, "same category skips ask");

    // A different danger category ("runs as another user") is not covered and still asks.
    guard
        .authorize_with_policy(
            GuardPolicy::Standard,
            "scout",
            Some(&chat1),
            "sudo ls",
            None,
        )
        .await
        .unwrap();
    assert_eq!(asks.load(Ordering::SeqCst), 2, "different category asks");

    // A different conversation is not covered by conv-1's session grant.
    guard
        .authorize_with_policy(
            GuardPolicy::Standard,
            "scout",
            Some(&chat2),
            "rm -rf /tmp/outside-3",
            None,
        )
        .await
        .unwrap();
    assert_eq!(asks.load(Ordering::SeqCst), 3);

    // Clearing grants for conv-1 requires approval again.
    guard.clear_session_grants("conv-1");
    guard
        .authorize_with_policy(
            GuardPolicy::Standard,
            "scout",
            Some(&chat1),
            "rm -rf /tmp/outside-4",
            None,
        )
        .await
        .unwrap();
    assert_eq!(asks.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_prepared_launch_without_a_fence_is_judged_unfenced_even_with_sandbox_on() {
    let guard = Guard::new_with_reviewer_and_policy(
        Arc::new(NoChat),
        None,
        Vec::new(),
        PathBuf::from("/tmp"),
        true,
        None,
        Arc::new(AtomicU8::new(0)),
    );
    let fence = crate::seatbelt::Fence {
        writable: vec![PathBuf::from("/tmp")],
        protected: Vec::new(),
    };
    let judge = |fence: Option<crate::seatbelt::Fence>| {
        let guard = guard.clone();
        async move {
            guard
                .authorize_prepared_launch(
                    GuardPolicy::Standard,
                    "main",
                    None,
                    "cargo test",
                    None,
                    None,
                    fence.as_ref(),
                    false,
                )
                .await
        }
    };
    assert!(judge(Some(fence)).await.is_ok());
    assert!(judge(None).await.is_err(), "an unfenced launch waits for the user");
}
