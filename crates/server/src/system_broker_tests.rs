//! Shell confinement, worktree isolation, and absence of caller-token env vars.
use std::{path::Path, sync::Arc};

use rushdino_agent::{
    caller::{Caller, PermissionPolicy},
    ShellExecRequest, SystemBroker,
};

use super::LocalSystemBroker;

async fn broker(home: &Path) -> LocalSystemBroker {
    let pool = rushdino_common::test_db::file_pool(&home.join("data.db"))
        .await
        .expect("open db");
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(Arc::new(pool)));
    LocalSystemBroker::new(crate::input_request_gate::InputRequestGate::new(), runtime)
}

fn request(
    home: &Path,
    command: &str,
    caller: Option<Caller>,
    timeout_secs: u64,
) -> ShellExecRequest {
    ShellExecRequest {
        workspace_only: false,
        workspace_fenced: false,
        permission_policy: PermissionPolicy::Standard,
        command: command.to_owned(),
        workspace: home.to_path_buf(),
        runtime_home: home.join("runtime"),
        host_cwd: None,
        timeout_secs,
        session_id: None,
        conversation_id: caller.as_ref().and_then(|c| c.conversation.clone()),
        run_id: None,
        caller,
    }
}

fn bronto() -> Caller {
    Caller {
        actor: "bronto".into(),
        conversation: Some("desktop".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn agent_and_operator_shells_never_receive_caller_token_or_endpoint_env() {
    let home = tempfile::tempdir().unwrap();
    let broker = broker(home.path()).await;
    for caller in [Some(bronto()), None] {
        let req = request(
            home.path(),
            "printf '%s:%s:%s' \"${RUSHDINO_CALLER_TOKEN:-none}\" \"${RUSHDINO_HOST:-none}\" \"${RUSHDINO_PORT:-none}\"",
            caller,
            10,
        );
        let prepared = broker.prepare_shell(&req).await.unwrap();
        let launch = broker.activate_shell(&req, prepared).await.unwrap();
        assert!(launch.env.is_empty(), "{:?}", launch.env);
    }
}

#[tokio::test]
async fn full_access_shell_can_read_runtime_state_that_standard_shell_cannot() {
    if rushdino_agent::seatbelt::shell_fence().is_none() {
        eprintln!("sandbox unavailable; policy comparison not exercised");
        return;
    }
    eprintln!("testing with {:?}", rushdino_agent::seatbelt::shell_fence());
    let home = tempfile::tempdir().unwrap();
    let broker = broker(home.path()).await;
    let runtime = home.path().join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    std::fs::write(runtime.join("credentials.toml"), "sandbox-policy-test").unwrap();
    let command = format!("cat {}", runtime.join("credentials.toml").display());
    let standard = broker
        .execute_shell(request(home.path(), &command, Some(bronto()), 10))
        .await
        .unwrap();
    assert!(!standard.stdout.contains("sandbox-policy-test"));
    assert_ne!(standard.exit_status, "exit status: 0");

    let full = Caller {
        permission_policy: PermissionPolicy::FullAccess,
        ..bronto()
    };
    let mut req = request(home.path(), &command, Some(full), 10);
    req.permission_policy = PermissionPolicy::FullAccess;
    let output = broker.execute_shell(req).await.unwrap();
    assert!(output.stdout.contains("sandbox-policy-test"), "{output:?}");
    assert_eq!(output.exit_status, "exit status: 0");
}

#[tokio::test]
async fn delegated_shell_cannot_write_outside_its_worktree_in_either_policy() {
    let home = tempfile::tempdir().unwrap();
    let broker = broker(home.path()).await;
    let workspace = home.path().join("worktree");
    std::fs::create_dir(&workspace).unwrap();
    let original = home.path().join("original");
    std::fs::write(&original, "unchanged").unwrap();
    for policy in [PermissionPolicy::Standard, PermissionPolicy::FullAccess] {
        let caller = Caller {
            permission_policy: policy,
            ..bronto()
        };
        let mut req = request(
            home.path(),
            &format!("echo changed > '{}'", original.display()),
            Some(caller),
            10,
        );
        req.workspace = workspace.clone();
        req.permission_policy = policy;
        req.workspace_only = true;
        let result = broker.execute_shell(req).await;
        if rushdino_agent::seatbelt::shell_fence().is_some() {
            assert_ne!(result.unwrap().exit_status, "exit status: 0");
        } else {
            assert!(result.is_err(), "an unavailable fence must fail closed");
        }
        assert_eq!(std::fs::read_to_string(&original).unwrap(), "unchanged");
    }
}

#[tokio::test]
async fn sandbox_off_runs_build_and_ordinary_shells_unfenced_but_keeps_a_delegates_folder() {
    if rushdino_agent::seatbelt::shell_fence().is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("data.db"))
        .await
        .expect("open db");
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(Arc::new(pool)));
    let broker = LocalSystemBroker::new(
        crate::input_request_gate::InputRequestGate::new(),
        runtime.clone(),
    );
    // A Build folder is stored canonical.
    let workspace = home.path().canonicalize().unwrap();
    let launch = |workspace_fenced: bool, workspace_only: bool| {
        let mut req = request(&workspace, "true", None, 10);
        req.workspace_fenced = workspace_fenced;
        req.workspace_only = workspace_only;
        req
    };
    assert!(runtime.sandbox(), "Sandbox is on by default");
    for (fenced, only) in [(false, false), (true, false), (false, true)] {
        let prepared = broker.prepare_shell(&launch(fenced, only)).await.unwrap();
        assert!(prepared.fence.is_some(), "on: fenced={fenced} only={only}");
    }

    runtime.set_sandbox(false);
    for (fenced, only, expect_fence) in [
        (false, false, false),
        (true, false, false),
        (false, true, true),
    ] {
        let prepared = broker.prepare_shell(&launch(fenced, only)).await.unwrap();
        assert_eq!(
            prepared.fence.is_some(),
            expect_fence,
            "off: fenced={fenced} only={only}"
        );
    }
}
