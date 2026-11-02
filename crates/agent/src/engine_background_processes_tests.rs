use super::*;
use crate::{
    caller::PermissionPolicy,
    system_broker::{InputRequest, InputRequestResult, ShellExecResult, ShellLaunch, SystemBroker},
};
use async_trait::async_trait;

struct NoExecution;

#[async_trait]
impl SystemBroker for NoExecution {
    async fn execute_shell(&self, _: ShellExecRequest) -> Result<ShellExecResult> {
        panic!("unsupported policy must not execute")
    }

    async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
        Ok(ShellLaunch {
            workspace: request.workspace.clone(),
            cwd: request.workspace.clone(),
            fence: None,
            env: vec![],
            caller_token: None,
        })
    }

    async fn request_user_input(&self, _: InputRequest) -> Result<InputRequestResult> {
        panic!("unsupported policy must not ask")
    }
}

#[tokio::test]
async fn auto_review_without_trusted_task_cannot_start_a_background_process() {
    let home = tempfile::tempdir().unwrap();
    let broker = Arc::new(NoExecution);
    let processes = BackgroundProcesses::new(home.path().join("processes"));
    let launcher = ProcessLauncher {
        processes: processes.clone(),
        guard: Guard::new(broker.clone(), None, Vec::new(), home.path().into(), true),
        library: Arc::new(Library::new(
            sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap(),
            home.path().into(),
            None,
        )),
        broker,
        home: home.path().into(),
        safety: crate::safety::test_safety().await,
    };
    let caller = Caller {
        actor: "scout".into(),
        permission_policy: PermissionPolicy::AutoReview,
        ..Caller::default()
    };

    let error = launcher
        .start(
            Some(&caller),
            StartProcess {
                command: "echo started".into(),
                ..StartProcess::default()
            },
        )
        .await
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("automatic approval review is unavailable"));
    assert!(processes.list(None).is_empty());
}
