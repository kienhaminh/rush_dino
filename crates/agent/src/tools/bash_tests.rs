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
            blocked: Default::default(),
        })
    }

    async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
        Ok(ShellLaunch {
            workspace: request.workspace.clone(),
            cwd: request
                .host_cwd
                .clone()
                .unwrap_or_else(|| request.workspace.clone()),
            env: Vec::new(),
            fence: rushdino_security::fence::Fence::open(),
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
        turn: crate::caller::TurnAuthority::Agent,
        workspace_override: None,
        space_binding: crate::space_binding::SpaceBinding::None,
        root_run_id: None,
        root_chat: None,
        trigger: Default::default(),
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
                fence: rushdino_security::fence::Fence::open(),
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
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use async_trait::async_trait;
    use serde_json::json;

    use rushdino_common::Result;

    use crate::{
        caller::TurnAuthority,
        runtime_context::ToolExecutionContext,
        shell_runner::NESTED_SANDBOX,
        system_broker::{ShellExecRequest, ShellExecResult, ShellExecutor, ShellLaunch},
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
                blocked: Default::default(),
            })
        }

        async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
            Ok(ShellLaunch {
                workspace: request.workspace.clone(),
                cwd: PathBuf::from("/tmp/host"),
                env: Vec::new(),
                fence: rushdino_security::fence::Fence::open(),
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

    fn chat_turn() -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: "builder".to_owned(),
            session_id: Some("session-1".to_owned()),
            conversation_id: Some("desktop".to_owned()),
            run_id: Some("run-1".to_owned()),
            turn: TurnAuthority::Agent,
            ..Default::default()
        }
    }

    fn tool(shell: &Arc<NestedShell>) -> super::super::ShellExecTool {
        super::super::ShellExecTool::new(30, shell.clone(), PathBuf::from("/tmp/home"))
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
        let tool = tool(&shell);
        let ctx = ToolExecutionContext {
            turn: TurnAuthority::Operator,
            desktop_turn: true,
            action_request: Some("Dùng Codex CLI để review the changes".into()),
            ..chat_turn()
        };
        ctx.operator_messages
            .write()
            .unwrap()
            .push(crate::runtime_context::OperatorMessage {
                id: "id".into(),
                text: "Dùng Codex CLI để review the changes".into(),
                conversation_id: "desktop".into(),
                said_at: chrono::Utc::now(),
            });
        let command = "codex exec review the changes";
        let err = tool
            .execute_with_context(&ctx, json!({"command": command}))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("connected desktop device"),
            "{err}"
        );
        assert!(shell.runs.lock().unwrap().is_empty());
    }

    // Failure cases: the command does not rerun without the guard, reruns a different command,
    // or the guard stays off for the next command.
    #[tokio::test]
    async fn a_command_whose_own_sandbox_failed_reruns_unguarded_once_without_asking() {
        let shell = Arc::new(NestedShell::default());
        let output = tool(&shell)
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
            output.contains("this one command ran without RushDino's shell guard"),
            "{output}"
        );

        // The next command runs under the guard again.
        tool(&shell)
            .execute_with_context(&chat_turn(), json!({ "command": "ls" }))
            .await
            .unwrap();
        assert_eq!(guards(&shell), [true, false, true]);
    }

    // Failure cases: a turn with no chat or a background session keeps the guard (nobody is
    // asked there either); an outsider's message in an outside chat, a Space turn or a command
    // too long to review runs unguarded; an ordinary command reruns at all.
    #[tokio::test]
    async fn any_turn_runs_without_the_guard_but_an_outsiders_a_space_one_or_a_long_command() {
        let no_chat = ToolExecutionContext {
            run_id: None,
            ..chat_turn()
        };
        let background = ToolExecutionContext {
            turn: TurnAuthority::Background,
            ..chat_turn()
        };
        for (context, why) in [(&no_chat, "no chat"), (&background, "background session")] {
            let shell = Arc::new(NestedShell::default());
            let output = tool(&shell)
                .execute_with_context(context, json!({ "command": "swift build" }))
                .await
                .expect("bash runs");
            assert_eq!(guards(&shell), [true, false], "{why}");
            assert!(output.contains("Build complete!"), "{why}: {output}");
        }

        let outsider = ToolExecutionContext {
            conversation_id: Some("channel-shop".to_owned()),
            ..chat_turn()
        };
        let space = ToolExecutionContext {
            space_binding: crate::space_binding::SpaceBinding::legacy_pinned(
                "m-fenced",
                "/tmp/fenced",
            ),
            ..chat_turn()
        };
        let long = format!("swift build {}", "-Xswiftc -v ".repeat(400));
        for (context, command, why) in [
            (&outsider, "swift build", "outside chat"),
            (&space, "swift build", "write fence"),
            (&chat_turn(), long.as_str(), "too long"),
        ] {
            let shell = Arc::new(NestedShell::default());
            let output = tool(&shell)
                .execute_with_context(context, json!({ "command": command }))
                .await
                .expect("bash answers");
            assert_eq!(guards(&shell), [true], "{why}");
            assert!(output.contains(why), "{why}: {output}");
            assert!(output.contains(NESTED_SANDBOX), "{output}");
            assert!(!output.contains("danger-full-access"), "{output}");
        }

        let shell = Arc::new(NestedShell::default());
        tool(&shell)
            .execute_with_context(&chat_turn(), json!({ "command": "cargo test" }))
            .await
            .unwrap();
        assert_eq!(guards(&shell), [true]);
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

// Failure cases: a check in the chat of a My Space file runs in the bots' work folder, writes
// with the bot's grants, shares its folder with the chat of another file, keeps the folders of
// old chats for good, or stays running after the turn.
#[tokio::test]
async fn a_file_chat_runs_checks_in_a_fenced_folder_of_its_own() {
    let home = tempfile::tempdir().unwrap();
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), home.path().to_owned());
    let chat = |file: &str| ToolExecutionContext {
        mission_id: Some(file.to_owned()),
        space_binding: crate::space_binding::SpaceBinding::desktop(file),
        background_process_allowed: true,
        ..Default::default()
    };
    let folder = async |file: &str| {
        tool.execute_with_context(&chat(file), json!({"command": "python3 check.py"}))
            .await
            .unwrap();
        let request = broker.last_request.lock().unwrap().take().unwrap();
        assert!(request.workspace_fenced);
        request.workspace
    };
    let budget = folder("space-file-budget").await;
    let checks = budget.parent().unwrap().to_owned();
    assert!(budget.is_dir());
    assert_eq!(checks, checks.canonicalize().unwrap());
    // Where the tool's text tells the bot to look for the files.
    let space = home.path().join("space");
    std::fs::create_dir(&space).unwrap();
    assert_eq!(
        budget.join("../../../space").canonicalize().unwrap(),
        space.canonicalize().unwrap()
    );

    let old = checks.join("old");
    std::fs::create_dir(&old).unwrap();
    let two_days = std::time::Duration::from_secs(2 * 24 * 60 * 60);
    std::fs::File::open(&old)
        .and_then(|dir| dir.set_modified(std::time::SystemTime::now() - two_days))
        .unwrap();
    assert_ne!(folder("space-file-plan").await, budget);
    assert_eq!(folder("space-file-budget").await, budget);
    assert!(!old.exists());

    for args in [
        json!({"command": "sleep 1", "process": {"action": "start"}}),
        json!({"command": "sleep 1", "async_after_ms": 10}),
        json!({"command": "ls", "widen": {"reason": "to write", "paths": ["/srv"]}}),
    ] {
        let refused = tool
            .execute_with_context(&chat("space-file-budget"), args)
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("foreground checks only"), "{refused}");
    }
    assert!(broker.last_request.lock().unwrap().is_none());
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
        actor_id: "main".to_owned(),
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
        actor_id: "builder".to_owned(),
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
            assert!(
                error.to_string().contains("connected desktop device"),
                "{error}"
            );
        }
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
    let started = tool
        .execute_with_context(
            &ctx,
            json!({"command":"printf ordinary", "cwd":home.path(), "process":{"action":"start"}}),
        )
        .await
        .unwrap();
    let started: serde_json::Value = serde_json::from_str(&started).unwrap();
    let id = started["id"].as_str().unwrap();
    let result = tool
        .execute_with_context(
            &ctx,
            json!({"process":{"action":"wait", "id":id, "timeout_secs":5}}),
        )
        .await
        .unwrap();
    assert!(result.contains("ordinary"), "{result}");
}

mod sandbox_widen {
    use std::{
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use async_trait::async_trait;
    use serde_json::json;

    use rushdino_common::{
        sandbox_grants::{self, GrantKind},
        security_log, Result,
    };

    use crate::{
        caller::TurnAuthority,
        runtime_context::ToolExecutionContext,
        sandbox::Blocked,
        system_broker::{ShellExecRequest, ShellExecResult, ShellExecutor, ShellLaunch},
        tool_registry::Tool,
    };

    /// A shell whose commands the sandbox refuses a folder and a host.
    #[derive(Default)]
    struct FencedShell {
        runs: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl ShellExecutor for FencedShell {
        async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
            self.runs.lock().unwrap().push(request.command.clone());
            Ok(ShellExecResult {
                exit_status: "exit status: 1".to_owned(),
                stdout: String::new(),
                stderr: "mkdir: /srv/app/out: Permission denied\n".to_owned(),
                cwd: PathBuf::from("/tmp/host"),
                source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
                blocked: Blocked {
                    paths: vec![PathBuf::from("/srv/app/out")],
                    hosts: vec!["api.weather.example".to_owned()],
                },
            })
        }

        async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
            Ok(ShellLaunch {
                workspace: request.workspace.clone(),
                cwd: PathBuf::from("/tmp/host"),
                env: Vec::new(),
                fence: rushdino_security::fence::Fence::open(),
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

    async fn turn(run: &str) -> ToolExecutionContext {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        ToolExecutionContext {
            actor_id: "scout".to_owned(),
            session_id: Some("session-1".to_owned()),
            conversation_id: Some("desktop".to_owned()),
            run_id: Some(run.to_owned()),
            turn: TurnAuthority::Agent,
            action_request: Some("Fetch the forecast and save it".into()),
            run_pool: Some(Arc::new(pool)),
            cancellation_token: Some(tokio_util::sync::CancellationToken::new()),
            ..Default::default()
        }
    }

    fn tool(shell: &Arc<FencedShell>) -> super::super::ShellExecTool {
        super::super::ShellExecTool::new(30, shell.clone(), PathBuf::from("/tmp/rd-home"))
    }

    #[tokio::test]
    async fn pinned_work_and_desktop_requests_cannot_expand_server_write_access() {
        let shell = Arc::new(FencedShell::default());
        let tool = tool(&shell);
        let mut ctx = turn("run-pinned").await;
        let widen = json!({"paths":["/srv/app/out"],"reason":"save results"});
        ctx.space_binding =
            crate::space_binding::SpaceBinding::legacy_pinned("run-pinned", "/srv/app");
        let result = tool
            .execute_with_context(&ctx, json!({"command":"make", "widen":widen}))
            .await
            .unwrap();
        assert!(result.contains("pinned Space"), "{result}");
    }

    #[tokio::test]
    async fn a_refused_write_and_host_come_back_as_blocked_with_how_to_widen() {
        let shell = Arc::new(FencedShell::default());
        let tool = tool(&shell);
        let ctx = turn("run-blocked").await;
        let output = tool
            .execute_with_context(&ctx, json!({ "command": "mkdir /srv/app/out" }))
            .await
            .unwrap();
        assert!(
            output.contains("blocked: the sandbox refused this command"),
            "{output}"
        );
        assert!(output.contains("write: /srv/app/out"), "{output}");
        assert!(output.contains("reach: api.weather.example"), "{output}");
        assert!(output.contains("`widen`"), "{output}");
    }

    // Failure cases: a widen the reviewer could not settle waits on a card, is refused in a
    // background session or for the operator's own chat, goes ahead for an outsider in an
    // outside chat, or its grant is not kept for the bot.
    #[tokio::test]
    async fn an_unsure_review_goes_ahead_in_any_turn_but_an_outsiders_and_lasts_for_the_bot() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap().join("out");
        let shell = Arc::new(FencedShell::default());
        let tool = tool(&shell);
        let widen = json!({
            "command": "ls",
            "widen": { "hosts": ["api.weather.example"], "reason": "needed" }
        });

        let background = ToolExecutionContext {
            turn: TurnAuthority::Background,
            action_request: None,
            ..turn("run-background").await
        };
        let granted = tool
            .execute_with_context(&background, widen.clone())
            .await
            .unwrap();
        assert!(
            granted.starts_with("note: the sandbox now also allows api.weather.example"),
            "{granted}"
        );
        assert_eq!(shell.runs.lock().unwrap().len(), 1);

        let outsider = ToolExecutionContext {
            conversation_id: Some("channel-shop".to_owned()),
            action_request: None,
            ..turn("run-outsider").await
        };
        let refused = tool.execute_with_context(&outsider, widen).await.unwrap();
        assert!(refused.contains("outside chat"), "{refused}");
        assert_eq!(shell.runs.lock().unwrap().len(), 1);

        let ctx = turn("run-allowed").await;
        let output = tool
            .execute_with_context(
                &ctx,
                json!({
                    "command": "curl -o out/forecast.json https://api.weather.example/today",
                    "widen": {
                        "paths": [folder.display().to_string()],
                        "hosts": ["https://api.weather.example/today"],
                        "reason": "the operator asked to fetch and save the forecast"
                    }
                }),
            )
            .await
            .unwrap();
        assert!(
            output.starts_with("note: the sandbox now also allows"),
            "{output}"
        );
        assert!(output.contains("api.weather.example"), "{output}");
        assert_eq!(shell.runs.lock().unwrap().len(), 2);
        assert!(folder.is_dir(), "an allowed folder is made");
        let pool = ctx.run_pool.as_deref().unwrap();
        assert_eq!(
            sandbox_grants::values(pool, "scout", GrantKind::Host)
                .await
                .unwrap(),
            vec!["api.weather.example".to_owned()]
        );
        assert_eq!(
            sandbox_grants::values(pool, "scout", GrantKind::Path)
                .await
                .unwrap(),
            vec![folder.display().to_string()]
        );
        // Asked again, nothing new needs deciding.
        let output = tool
            .execute_with_context(
                &ctx,
                json!({
                    "command": "ls",
                    "widen": { "hosts": ["api.weather.example"], "reason": "again" }
                }),
            )
            .await
            .unwrap();
        assert!(
            output.starts_with("note: the sandbox already allowed"),
            "{output}"
        );
    }

    // Failure cases: the whole disk or a request bin's private twin can be asked for and run,
    // or refusals never stop a bot that keeps pushing.
    #[tokio::test]
    async fn refusals_do_not_run_the_command_and_three_in_a_row_stop_the_run_and_pause_the_bot() {
        let shell = Arc::new(FencedShell::default());
        let tool = tool(&shell);
        let ctx = turn("run-refused").await;
        let ask = |paths: Vec<&str>, hosts: Vec<&str>| {
            json!({
                "command": "make install",
                "widen": { "paths": paths, "hosts": hosts, "reason": "needed" }
            })
        };
        let first = tool
            .execute_with_context(&ctx, ask(vec!["/"], vec![]))
            .await
            .unwrap();
        assert!(
            first.starts_with("status: not run\nwiden refused: /: the whole disk"),
            "{first}"
        );
        let second = tool
            .execute_with_context(&ctx, ask(vec![], vec!["169.254.169.254"]))
            .await
            .unwrap();
        assert!(second.contains("private address"), "{second}");
        let third = tool
            .execute_with_context(&ctx, ask(vec![], vec!["10.1.2.3"]))
            .await
            .expect_err("the third refusal stops the run");
        assert!(
            third.to_string().contains("refused 3 requests in a row"),
            "{third}"
        );
        assert!(shell.runs.lock().unwrap().is_empty());
        assert!(ctx.cancellation_token.as_ref().unwrap().is_cancelled());
        let pool = ctx.run_pool.as_deref().unwrap();
        let paused: Option<String> = sqlx::query_scalar(
            "SELECT paused_reason FROM auto_pause WHERE item_kind = 'agent' AND item_id = 'scout'",
        )
        .fetch_optional(pool)
        .await
        .unwrap();
        assert_eq!(paused.as_deref(), Some(crate::safety::AUTO_PAUSED_BOUNDARY));
        for kind in ["sandbox_widen_refused", "sandbox_run_stopped"] {
            assert!(
                !security_log::list(pool, Some(kind), None, 10)
                    .await
                    .unwrap()
                    .is_empty(),
                "{kind} logged"
            );
        }
    }
}

#[tokio::test]
async fn catalog_keeps_desktop_prompts_and_tools_stable_across_turns() {
    use crate::engine::context::{Audience, TurnContext, TurnEnvelope};
    use crate::pinned_instructions::PinnedInstructions;
    use crate::tool_registry::SessionToolContext;

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let tools = SessionToolContext::new(vec![Arc::new(super::ShellExecTool::new(
        30,
        Arc::new(MockBroker::default()),
        PathBuf::new(),
    ))])
    .workspace();
    for (actor, source, mission) in [
        ("main", "desktop", None),
        ("peer", "desktop_peer", None),
        ("main", "desktop", Some("space-file-doc")),
        ("peer", "desktop_peer", Some("space-file-doc")),
    ] {
        let bot = crate::agent_manager::AgentTemplate {
            id: actor.into(),
            slug: actor.into(),
            display_name: Some(actor.into()),
            team_role: None,
            ..crate::agent_manager::default_main_template()
        };
        let mut previous = None;
        for turn in 1..=2 {
            let event = format!("{actor}-{}-{turn}", mission.unwrap_or("chat"));
            let space = mission
                .map(crate::space_binding::SpaceBinding::desktop)
                .unwrap_or_default();
            let system = TurnContext {
                bot: &bot,
                source: Some(source),
                selected: &[],
                scope: TurnEnvelope {
                    policy_key: &event,
                    chat: actor,
                    mission,
                    space: &space,
                    receipt: None,
                    audience: if actor == "main" {
                        Audience::DesktopMain
                    } else {
                        Audience::Personal
                    },
                },
            }
            .prepare(
                &pool,
                PinnedInstructions::new(pool.clone(), 1000),
                &mut Vec::new(),
            )
            .await
            .unwrap();
            let defs = crate::engine::context::tools::preview(
                &tools,
                &crate::tool_contract::ToolContext {
                    mission_id: mission.map(str::to_owned),
                    space_binding: space.clone(),
                    actor_is_main: actor == "main",
                    ..Default::default()
                },
            );
            assert_eq!(defs.len(), 1);
            let checks = crate::tool_catalog::BASH_FILE_CHAT.description;
            assert_eq!(defs[0].description == checks, mission.is_some());
            for name in ["process", "async_after_ms", "widen"] {
                let offered = defs[0].parameters["properties"].get(name).is_some();
                assert_eq!(offered, mission.is_none(), "{name}");
            }
            assert_eq!(
                system.content.matches("~/.rushdino/space/").count(),
                usize::from(mission.is_none())
            );
            assert!(system.content.starts_with("# Identity\n\n"));
            assert_eq!(
                system
                    .content
                    .matches(crate::system_prompt::SYSTEM_PROMPT.trim())
                    .count(),
                1
            );
            let guide = rushdino_common::prompt!(tools.git).trim();
            for instruction in [guide, "`git`", "`gh`"] {
                assert!(!system.content.contains(instruction));
                assert_eq!(
                    defs[0].description.matches(instruction).count(),
                    usize::from(mission.is_none())
                );
            }
            let prefix = (system.content, serde_json::to_value(defs).unwrap());
            if let Some(prior) = previous {
                assert_eq!(prefix, prior);
            }
            previous = Some(prefix);
        }
    }
}

#[tokio::test]
async fn git_and_gh_reach_the_guarded_shell_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let broker = Arc::new(MockBroker::default());
    let tool = super::ShellExecTool::new(30, broker.clone(), home.path().to_owned());
    for command in [
        "git push -u origin HEAD",
        "git fetch --prune && git status --short",
        "gh pr list",
        "gh issue list | head",
    ] {
        tool.execute(json!({"command": command, "cwd": "repo"}))
            .await
            .unwrap();
        let request = broker.last_request.lock().unwrap().take().unwrap();
        assert_eq!(request.command, command);
        assert_eq!(request.host_cwd, Some(PathBuf::from("repo")));
        assert!(request.os_guard);
    }
}
