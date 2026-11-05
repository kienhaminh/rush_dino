use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use serde_json::json;

use rushdino_common::Result;

use super::{references_sensitive_file, ToolExecutionContext};
use crate::{
    system_broker::{
        InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult, ShellLaunch,
        SystemBroker,
    },
    tool_registry::Tool,
};

#[derive(Default)]
struct MockBroker {
    last_request: Mutex<Option<ShellExecRequest>>,
}

#[async_trait]
impl SystemBroker for MockBroker {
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
            fence: None,
            env: vec![],
            caller_token: None,
        })
    }

    async fn execute_prepared_shell(
        &self,
        request: ShellExecRequest,
        _: ShellLaunch,
    ) -> Result<ShellExecResult> {
        self.execute_shell(request).await
    }

    async fn request_user_input(&self, _request: InputRequest) -> Result<InputRequestResult> {
        Ok(InputRequestResult::cancelled())
    }
}

#[tokio::test]
async fn shell_exec_forwards_request_to_broker() {
    let broker = Arc::new(MockBroker::default());
    let library = Arc::new(crate::library::Library::new(
        sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool"),
        PathBuf::from("/tmp/home"),
        None,
    ));
    let policy = Arc::new(std::sync::atomic::AtomicU8::new(0));
    let tool = super::ShellExecTool::new(
        30,
        broker.clone(),
        PathBuf::from("/tmp/home"),
        library,
        crate::danger::Guard::new_with_reviewer_and_policy(
            broker.clone(),
            None,
            vec![],
            PathBuf::from("/tmp"),
            true,
            None,
            policy.clone(),
        ),
        crate::safety::test_safety().await,
    );

    let context = ToolExecutionContext {
        actor_id: "main".to_owned(),
        session_id: Some("session-1".to_owned()),
        conversation_id: Some("conv-1".to_owned()),
        run_id: Some("run-1".to_owned()),
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::FullAccess,
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    };
    let output = super::with_tool_execution_context(
        context.clone(),
        tool.execute(json!({
            "command": "pwd",
            "cwd": "/tmp/example"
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
    assert_eq!(request.command, "pwd");
    assert_eq!(
        request.permission_policy,
        crate::caller::PermissionPolicy::Standard
    );
    assert_eq!(request.timeout_secs, 30);
    assert_eq!(request.host_cwd, Some(PathBuf::from("/tmp/example")));
    assert_eq!(request.session_id.as_deref(), Some("session-1"));
    assert_eq!(request.conversation_id.as_deref(), Some("conv-1"));
    assert_eq!(request.run_id.as_deref(), Some("run-1"));
    assert!(output.contains("cwd: /tmp/host"));

    assert!(super::with_tool_execution_context(
        context,
        tool.execute(json!({"command":"cat credentials.toml"}))
    )
    .await
    .is_err());
    policy.store(2, std::sync::atomic::Ordering::SeqCst);
    tool.execute(json!({"command":"cat credentials.toml"}))
        .await
        .unwrap();
    assert_eq!(
        broker
            .last_request
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .permission_policy,
        crate::caller::PermissionPolicy::FullAccess
    );
}

#[tokio::test]
async fn shell_exec_accepts_bounded_long_checks_and_rejects_invalid_deadlines_before_launch() {
    let broker = Arc::new(MockBroker::default());
    let library = Arc::new(crate::library::Library::new(
        sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool"),
        PathBuf::from("/tmp/home"),
        None,
    ));
    let tool = super::ShellExecTool::new(
        30,
        broker.clone(),
        PathBuf::from("/tmp/home"),
        library,
        crate::danger::Guard::new(broker.clone(), None, vec![], PathBuf::from("/tmp"), true),
        crate::safety::test_safety().await,
    );
    tool.execute(json!({"command":"cargo test --workspace", "timeoutSeconds":900}))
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
    let library = Arc::new(crate::library::Library::new(
        sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool"),
        PathBuf::from("/tmp/home"),
        None,
    ));
    let tool = super::ShellExecTool::new(
        30,
        broker.clone(),
        PathBuf::from("/tmp/home"),
        library,
        crate::danger::Guard::new(broker.clone(), None, vec![], PathBuf::from("/tmp"), true),
        crate::safety::test_safety().await,
    );
    for command in ["npm run dev &", "nohup python -m http.server"] {
        let error = tool
            .execute(json!({ "command": command }))
            .await
            .expect_err("backgrounded command admitted")
            .to_string();
        assert!(error.contains("rushdino process start"), "{error}");
        assert!(broker.last_request.lock().unwrap().is_none());
    }
    tool.execute(json!({"command": "cargo build && cargo test"}))
        .await
        .expect("a chained command runs");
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

#[tokio::test]
async fn workspace_only_closes_the_project_folders_to_shell_writes() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("test.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO projects(id,name,created_at,updated_at) VALUES('shop','shop','now','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO project_folders(id,project_id,path,name,created_at) \
         VALUES('folder','shop','/work/shop','shop','now')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let broker = Arc::new(MockBroker::default());
    let library = Arc::new(crate::library::Library::new(
        pool,
        home.path().to_path_buf(),
        None,
    ));
    let tool = super::ShellExecTool::new(
        30,
        broker.clone(),
        home.path().to_path_buf(),
        library,
        crate::danger::Guard::new(broker.clone(), None, vec![], PathBuf::from("/tmp"), true),
        crate::safety::test_safety().await,
    );
    let writable =
        |broker: &MockBroker| broker.last_request.lock().unwrap().take().unwrap().writable;
    let project = || Some(crate::project_scope::ProjectScope::Project("shop".into()));

    crate::project_scope::within(project(), tool.execute(json!({"command":"true"})))
        .await
        .unwrap();
    assert_eq!(writable(&broker), vec![PathBuf::from("/work/shop")]);

    crate::project_scope::within(
        project(),
        super::workspace_only(tool.execute(json!({"command":"true"}))),
    )
    .await
    .unwrap();
    assert!(writable(&broker).is_empty());
}

#[test]
fn long_output_keeps_its_head_and_tail_and_says_what_was_cut() {
    let text: String = (0..50_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let clipped = super::clip_output(&text, 1_000);
    assert!(clipped.starts_with(&text[..500]));
    assert!(clipped.ends_with(&text[text.len() - 500..]));
    assert!(clipped.contains("49000 characters omitted"), "{clipped}");
    assert_eq!(super::clip_output("short", 1_000), "short");
    // Cuts fall on character boundaries.
    let vietnamese = "đ".repeat(3_000);
    let clipped = super::clip_output(&vietnamese, 1_000);
    assert!(clipped.starts_with(&"đ".repeat(500)));
}
