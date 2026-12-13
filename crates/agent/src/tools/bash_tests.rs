use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use serde_json::json;

use rushdino_common::Result;

use crate::shell_runner::references_sensitive_file;
use crate::{
    runtime_context::ToolExecutionContext,
    system_broker::{ShellExecRequest, ShellExecResult, ShellExecutor, ShellLaunch},
    tool_registry::Tool,
};

#[derive(Default)]
struct MockBroker {
    last_request: Mutex<Option<ShellExecRequest>>,
}

#[async_trait]
impl ShellExecutor for MockBroker {
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        *self
            .last_request
            .lock()
            .expect("mock broker mutex should not be poisoned") = Some(request);
        Ok(ShellExecResult {
            exit_status: "exit status: 0".to_owned(),
            stdout: "ok".to_owned(),
            stderr: String::new(),
            cwd: PathBuf::from("/tmp/host"),
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        })
    }

    async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
        Ok(ShellLaunch {
            workspace: request.workspace.clone(),
            cwd: PathBuf::from("/tmp/host"),
            env: Vec::new(),
        })
    }

    async fn execute_prepared_shell(
        &self,
        request: ShellExecRequest,
        _: ShellLaunch,
    ) -> Result<ShellExecResult> {
        self.execute_shell(request).await
    }
}

#[tokio::test]
async fn shell_exec_forwards_request_to_broker() {
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), PathBuf::from("/tmp/home"));

    let context = ToolExecutionContext {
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
    };
    let output = tool
        .execute_with_context(
            &context,
            json!({
                "command": "pwd",
                "cwd": "/tmp/example"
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
    assert_eq!(request.command, "pwd");
    assert_eq!(request.timeout_secs, 30);
    assert_eq!(request.host_cwd, Some(PathBuf::from("/tmp/example")));
    assert_eq!(request.session_id.as_deref(), Some("session-1"));
    assert_eq!(request.conversation_id.as_deref(), Some("conv-1"));
    assert_eq!(request.run_id.as_deref(), Some("run-1"));
    assert!(output.contains("cwd: /tmp/host"));

    let refused = tool
        .execute_with_context(&context, json!({"command":"cat credentials.toml"}))
        .await
        .unwrap_err();
    assert_eq!(refused.error_code(), "credential_file_forbidden");
    assert!(tool
        .execute(json!({"command":"cat credentials.toml"}))
        .await
        .is_err());
}

#[tokio::test]
async fn shell_exec_accepts_bounded_long_checks_and_rejects_invalid_deadlines_before_launch() {
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), PathBuf::from("/tmp/home"));
    tool.execute(json!({"command":"cargo test --workspace", "timeout_seconds":900}))
        .await
        .expect("long check admitted");
    assert_eq!(
        broker
            .last_request
            .lock()
            .unwrap()
            .take()
            .unwrap()
            .timeout_secs,
        900
    );
    for value in [
        json!(0),
        json!(-1),
        json!(3601),
        json!(1.5),
        json!("900"),
        json!(null),
    ] {
        let result = tool
            .execute(json!({"command":"echo should-not-run", "timeoutSeconds":value}))
            .await;
        assert!(result.is_err(), "invalid deadline admitted: {value}");
        assert!(
            broker.last_request.lock().unwrap().is_none(),
            "invalid deadline reached the executor"
        );
    }
}

#[tokio::test]
async fn a_backgrounded_command_is_refused_with_a_hint_and_never_runs() {
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), PathBuf::from("/tmp/home"));
    for command in ["npm run dev &", "nohup python -m http.server"] {
        let error = tool
            .execute(json!({ "command": command }))
            .await
            .expect_err("backgrounded command admitted")
            .to_string();
        assert!(error.contains("process:"), "{error}");
        assert!(broker.last_request.lock().unwrap().is_none());
    }
    tool.execute(json!({"command": "cargo build && cargo test"}))
        .await
        .expect("a chained command runs");
}

#[tokio::test]
async fn shell_timeout_suggests_background_process() {
    struct TimeoutBroker;
    #[async_trait]
    impl ShellExecutor for TimeoutBroker {
        async fn execute_shell(&self, _request: ShellExecRequest) -> Result<ShellExecResult> {
            Err(rushdino_common::AppError::Agent(
                "shell_exec timed out".to_owned(),
            ))
        }
        async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
            Ok(ShellLaunch {
                workspace: request.workspace.clone(),
                cwd: PathBuf::from("/tmp"),
                env: Vec::new(),
            })
        }
        async fn execute_prepared_shell(
            &self,
            request: ShellExecRequest,
            _: ShellLaunch,
        ) -> Result<ShellExecResult> {
            self.execute_shell(request).await
        }
    }

    let tool = super::ShellExecTool::new(1, Arc::new(TimeoutBroker), PathBuf::from("/tmp/home"));
    let err = tool
        .execute(json!({ "command": "sleep 10" }))
        .await
        .expect_err("timed out shell should return error")
        .to_string();
    assert!(err.contains("timed out"), "{err}");
    assert!(err.contains("process:"), "{err}");
}

#[test]
fn env_files_are_sensitive_but_environ_is_not() {
    for command in [
        "cat .env",
        "cat app/.env.local",
        "source .envrc",
        "cp prod.env /tmp",
        "cat ~/.rushdino/credentials.toml",
    ] {
        assert!(references_sensitive_file(command), "{command}");
    }
    for command in [
        "python3 -c 'import os; print(os.environ[\"TARGET\"])'",
        "printenv HOME",
        "ls src/environment",
    ] {
        assert!(!references_sensitive_file(command), "{command}");
    }
}

#[test]
fn env_templates_are_not_sensitive_but_a_real_env_file_beside_one_is() {
    for command in [
        "cat .env.example",
        "cat web/.env.sample | grep API",
        "diff .env.template .env.example",
        "git diff -- '.env.example'",
    ] {
        assert!(!references_sensitive_file(command), "{command}");
    }
    for command in [
        "cp .env.example .env",
        "cat .env.example .env.local",
        "cat .env.example.local",
        "cat .env.examples",
    ] {
        assert!(references_sensitive_file(command), "{command}");
    }
}

mod lifting_the_guard {
    use std::{
        collections::VecDeque,
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use async_trait::async_trait;
    use serde_json::json;

    use rushdino_common::Result;

    use crate::{
        caller::Turn,
        runtime_context::ToolExecutionContext,
        shell_runner::NESTED_SANDBOX,
        system_broker::{
            InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, ShellExecutor,
            ShellLaunch, UserInputBroker,
        },
        tool_registry::Tool,
    };

    /// A shell where a command's own sandbox fails under the OS guard and works without it.
    #[derive(Default)]
    struct NestedShell {
        runs: Mutex<Vec<ShellExecRequest>>,
    }

    #[async_trait]
    impl ShellExecutor for NestedShell {
        async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
            let nested = request.os_guard && request.command.contains("swift build");
            self.runs.lock().unwrap().push(request);
            Ok(ShellExecResult {
                exit_status: if nested {
                    "exit status: 1"
                } else {
                    "exit status: 0"
                }
                .to_owned(),
                stdout: if nested { "" } else { "Build complete!" }.to_owned(),
                stderr: if nested {
                    format!("{NESTED_SANDBOX}\n")
                } else {
                    String::new()
                },
                cwd: PathBuf::from("/tmp/host"),
                source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
            })
        }

        async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
            Ok(ShellLaunch {
                workspace: request.workspace.clone(),
                cwd: PathBuf::from("/tmp/host"),
                env: Vec::new(),
            })
        }

        async fn execute_prepared_shell(
            &self,
            request: ShellExecRequest,
            _: ShellLaunch,
        ) -> Result<ShellExecResult> {
            self.execute_shell(request).await
        }
    }

    /// The operator's answers in order (`None` closes the card unanswered), and what they saw.
    struct Operator {
        answers: Mutex<VecDeque<Option<&'static str>>>,
        asked: Mutex<Vec<InputRequest>>,
    }

    impl Operator {
        fn answering(answers: &[Option<&'static str>]) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers.iter().copied().collect()),
                asked: Mutex::default(),
            })
        }
    }

    #[async_trait]
    impl UserInputBroker for Operator {
        async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
            self.asked.lock().unwrap().push(request);
            Ok(match self.answers.lock().unwrap().pop_front().flatten() {
                Some(answer) => InputRequestResult::submitted(json!({ "answer": answer })),
                None => InputRequestResult::cancelled(),
            })
        }
    }

    fn chat_turn() -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: "builder".to_owned(),
            session_id: Some("session-1".to_owned()),
            conversation_id: Some("desktop".to_owned()),
            run_id: Some("run-1".to_owned()),
            turn: Turn::Agent,
            ..Default::default()
        }
    }

    fn tool(shell: &Arc<NestedShell>, operator: &Arc<Operator>) -> super::super::ShellExecTool {
        super::super::ShellExecTool::new(30, shell.clone(), PathBuf::from("/tmp/home"))
            .with_operator(operator.clone())
    }

    fn guards(shell: &NestedShell) -> Vec<bool> {
        shell
            .runs
            .lock()
            .unwrap()
            .iter()
            .map(|run| run.os_guard)
            .collect()
    }

    #[tokio::test]
    async fn declined_desktop_codex_never_runs_in_the_server_shell() {
        let shell = Arc::new(NestedShell::default());
        let operator = Operator::answering(&[None]);
        let tool = tool(&shell, &operator);
        let ctx = ToolExecutionContext {
            turn: Turn::Main,
            desktop_turn: true,
            ..chat_turn()
        };
        let command = "codex exec review the changes";
        let declined = tool
            .execute_with_context(&ctx, json!({"target":"client", "command":command}))
            .await
            .unwrap_err();
        assert!(declined.to_string().contains("declined"), "{declined}");

        // A mistaken retry without a target must also stop before launch.
        tool.execute_with_context(&ctx, json!({"command":command}))
            .await
            .unwrap_err();
        let asked = operator.asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(matches!(
            asked[0].computer,
            Some(crate::ClientTask::Codex { .. })
        ));
        assert!(shell.runs.lock().unwrap().is_empty());
    }

    // Failure cases: the command reruns without the guard on its own, reruns a different
    // command, or the operator cannot see what would run.
    #[tokio::test]
    async fn a_command_whose_own_sandbox_failed_reruns_unguarded_once_when_the_operator_allows() {
        let shell = Arc::new(NestedShell::default());
        let operator = Operator::answering(&[Some("once")]);
        let output = tool(&shell, &operator)
            .execute_with_context(&chat_turn(), json!({ "command": "swift build -c release" }))
            .await
            .expect("bash runs");

        assert_eq!(guards(&shell), [true, false]);
        assert!(shell
            .runs
            .lock()
            .unwrap()
            .iter()
            .all(|run| run.command == "swift build -c release"));
        assert!(output.contains("Build complete!"), "{output}");
        assert!(
            output.contains("the operator allowed this one command"),
            "{output}"
        );

        let asked = operator.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        let spec = &asked[0].payload.spec;
        assert!(spec.title.contains("builder"), "{}", spec.title);
        let description = spec.description.as_deref().unwrap_or_default();
        assert!(
            description.contains("swift build -c release"),
            "{description}"
        );
        assert!(description.contains("credentials"), "{description}");
        assert_eq!(asked[0].conversation_id, "desktop");
        assert_eq!(asked[0].run_id.as_deref(), Some("run-1"));

        // The next command runs under the guard again.
        tool(&shell, &operator)
            .execute_with_context(&chat_turn(), json!({ "command": "ls" }))
            .await
            .unwrap();
        assert_eq!(guards(&shell), [true, false, true]);
    }

    // Failure case: a refusal, or a card closed unanswered, still runs the command unguarded.
    #[tokio::test]
    async fn a_refusal_or_no_answer_keeps_the_guard_and_says_so() {
        for answer in [Some("deny"), None] {
            let shell = Arc::new(NestedShell::default());
            let operator = Operator::answering(&[answer]);
            let output = tool(&shell, &operator)
                .execute_with_context(&chat_turn(), json!({ "command": "swift build" }))
                .await
                .expect("bash answers");
            assert_eq!(guards(&shell), [true], "{answer:?}");
            assert_eq!(operator.asked.lock().unwrap().len(), 1);
            assert!(output.contains(NESTED_SANDBOX), "{output}");
            assert!(!output.contains("--disable-sandbox"), "{output}");
            assert!(!output.contains("danger-full-access"), "{output}");
            assert!(output.contains("did not allow"), "{output}");
        }
    }

    // Failure cases: a turn nobody can answer for, an outside chat, a background session or a
    // command too long to show whole asks the operator or runs unguarded; an ordinary command
    // asks at all.
    #[tokio::test]
    async fn only_a_chat_turn_with_a_command_shown_whole_asks() {
        let no_chat = ToolExecutionContext {
            run_id: None,
            ..chat_turn()
        };
        let channel = ToolExecutionContext {
            conversation_id: Some("channel-shop".to_owned()),
            ..chat_turn()
        };
        let background = ToolExecutionContext {
            turn: Turn::Background,
            ..chat_turn()
        };
        let long = format!("swift build {}", "-Xswiftc -v ".repeat(400));
        for (context, command, why) in [
            (&no_chat, "swift build", "no chat"),
            (&channel, "swift build", "outside chat"),
            (&background, "swift build", "background session"),
            (&chat_turn(), long.as_str(), "too long"),
        ] {
            let shell = Arc::new(NestedShell::default());
            let operator = Operator::answering(&[Some("once")]);
            let output = tool(&shell, &operator)
                .execute_with_context(context, json!({ "command": command }))
                .await
                .expect("bash answers");
            assert_eq!(guards(&shell), [true], "{why}");
            assert!(operator.asked.lock().unwrap().is_empty(), "{why}");
            assert!(output.contains(why), "{why}: {output}");
        }

        let shell = Arc::new(NestedShell::default());
        let operator = Operator::answering(&[Some("once")]);
        tool(&shell, &operator)
            .execute_with_context(&chat_turn(), json!({ "command": "cargo test" }))
            .await
            .unwrap();
        assert_eq!(guards(&shell), [true]);
        assert!(operator.asked.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn process_operations_are_rejected_in_restricted_contexts_before_launch() {
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), PathBuf::from("/tmp/home"));
    for args in [
        json!({"command":"sleep 1", "process":{"action":"start"}}),
        json!({"process":{"action":"list"}}),
        json!({"command":"sleep 1", "async_after_ms":10}),
    ] {
        let err = tool.execute(args).await.unwrap_err().to_string();
        assert!(err.contains("not available in this context"), "{err}");
        assert!(broker.last_request.lock().unwrap().is_none());
    }
}

#[tokio::test]
async fn supervised_operations_and_async_handoff_share_one_process() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let launcher = Arc::new(crate::engine::background_processes::ProcessLauncher {
        processes: crate::background_processes::BackgroundProcesses::new(home.path().join("bg")),
        broker: Arc::new(MockBroker::default()),
        home: home.path().to_owned(),
        safety: Arc::new(crate::safety::Safety::load(pool, 1).await.unwrap()),
        tracer: None,
    });
    let tool =
        super::ShellExecTool::new(30, Arc::new(MockBroker::default()), home.path().to_owned())
            .with_process_launcher(launcher);
    let ctx = ToolExecutionContext {
        background_process_allowed: true,
        ..Default::default()
    };
    let started = tool
        .execute_with_context(
            &ctx,
            json!({"command":"sleep 10", "process":{"action":"start", "name":"test-server"}}),
        )
        .await
        .unwrap();
    let started: serde_json::Value = serde_json::from_str(&started).unwrap();
    let id = started["id"].as_str().unwrap();
    let listed = tool
        .execute_with_context(&ctx, json!({"process":{"action":"list"}}))
        .await
        .unwrap();
    assert!(listed.contains(id));
    let status = tool
        .execute_with_context(&ctx, json!({"process":{"action":"status", "id":id}}))
        .await
        .unwrap();
    assert!(status.contains(id));
    tool.execute_with_context(&ctx, json!({"process":{"action":"stop", "id":id}}))
        .await
        .unwrap();
    let completed = tool
        .execute_with_context(
            &ctx,
            json!({
                "command":"printf early-exit", "async_after_ms":3_600_000
            }),
        )
        .await
        .unwrap();
    let completed: serde_json::Value = serde_json::from_str(&completed).unwrap();
    assert!(completed["process"]["id"].is_string());
    assert!(completed["tail"].to_string().contains("early-exit"));
    let handed_off = tool
        .execute_with_context(&ctx, json!({"command":"sleep 10", "async_after_ms":10}))
        .await
        .unwrap();
    let handoff: serde_json::Value = serde_json::from_str(&handed_off).unwrap();
    let id = handoff["id"].as_str().unwrap();
    tool.execute_with_context(&ctx, json!({"process":{"action":"stop", "id":id}}))
        .await
        .unwrap();
}

#[tokio::test]
async fn server_rejects_coding_cli_before_launch() {
    let broker = Arc::new(MockBroker::default());
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let launcher = Arc::new(crate::engine::background_processes::ProcessLauncher {
        processes: crate::background_processes::BackgroundProcesses::new(home.path().join("bg")),
        broker: broker.clone(),
        home: home.path().to_owned(),
        safety: Arc::new(crate::safety::Safety::load(pool, 1).await.unwrap()),
        tracer: None,
    });
    let tool = super::ShellExecTool::new(30, broker.clone(), home.path().to_owned())
        .with_process_launcher(launcher.clone());
    let ctx = ToolExecutionContext {
        background_process_allowed: true,
        ..Default::default()
    };
    for command in [
        "codex exec task",
        "cd src && env X=y /bin/claude",
        "true | agy",
        "exec 'opencode'",
        "if true; then codex<input.txt; fi",
        "/usr/bin/claude>result.txt",
    ] {
        for options in [
            json!({}),
            json!({"async_after_ms":10}),
            json!({"process":{"action":"start"}}),
        ] {
            let mut args = options;
            args["command"] = json!(command);
            let error = tool.execute_with_context(&ctx, args).await.unwrap_err();
            assert!(error.to_string().contains("target=client"), "{error}");
        }
        let legacy = super::super::background_process::BackgroundProcessTool::new(launcher.clone());
        let error = legacy
            .execute_with_context(&ctx, json!({"command":command, "action":"start"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("target=client"), "{error}");
    }
    assert!(broker.last_request.lock().unwrap().is_none());
    for command in [
        "echo codex",
        "rg 'claude' src",
        "printf 'a; codex exec b'",
        "git status",
    ] {
        crate::shell_runner::check_server_coding_cli(command).unwrap();
    }
    tool.execute_with_context(&ctx, json!({"command":"echo codex"}))
        .await
        .unwrap();
    assert_eq!(
        broker
            .last_request
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .command,
        "echo codex"
    );
    let legacy = super::super::background_process::BackgroundProcessTool::new(launcher);
    let started = legacy
        .execute_with_context(
            &ctx,
            json!({"command":"printf ordinary", "action":"start", "cwd":home.path()}),
        )
        .await
        .unwrap();
    let started: serde_json::Value = serde_json::from_str(&started).unwrap();
    let id = started["id"].as_str().unwrap();
    let result = legacy
        .execute_with_context(&ctx, json!({"action":"wait", "id":id, "timeout_secs":5}))
        .await
        .unwrap();
    assert!(result.contains("ordinary"), "{result}");
}
