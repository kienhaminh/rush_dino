//! An agent's shell command gets a caller token for exactly as long as it runs (ADR 0061).
//!
//! Failure modes this guards:
//! - the token outlives the command (finished or timed out), so a copy keeps working;
//! - the shell gets the self-reported caller JSON, or no token at all;
//! - the token shows in the command's output;
//! - an operator's command (no caller) gets a token.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rushdino_agent::{
    caller::{Caller, PermissionPolicy},
    caller_tokens::{CallerTokens, CALLER_TOKEN_ENV},
    ShellExecRequest, SystemBroker,
};

use super::LocalSystemBroker;

async fn broker(home: &Path) -> (LocalSystemBroker, Arc<CallerTokens>) {
    let pool = rushdino_common::test_db::file_pool(&home.join("data.db"))
        .await
        .expect("open db");
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(Arc::new(pool)));
    let tokens = runtime.caller_tokens().clone();
    let broker = LocalSystemBroker::new(
        crate::input_request_gate::InputRequestGate::new(),
        runtime,
        "127.0.0.1".to_owned(),
        45678,
    );
    (broker, tokens)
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

async fn read_when_written(path: &PathBuf) -> String {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.ends_with('\n') {
                return text.trim().to_owned();
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{} was never written", path.display());
}

#[tokio::test]
async fn a_shell_command_holds_its_token_only_while_it_runs_and_never_prints_it() {
    let home = tempfile::tempdir().unwrap();
    let (broker, tokens) = broker(home.path()).await;
    let broker = Arc::new(broker);
    let seen = home.path().join("token.txt");
    let done = home.path().join("done");
    let command = format!(
        "printenv {CALLER_TOKEN_ENV} > {seen}.tmp && mv {seen}.tmp {seen}; \
         echo \"stdout=${CALLER_TOKEN_ENV}\"; echo \"stderr=${CALLER_TOKEN_ENV}\" >&2; \
         echo \"old=${{RUSHDINO_CALLER:-none}}\"; \
         while [ ! -f {done} ]; do sleep 0.05; done",
        seen = seen.display(),
        done = done.display(),
    );
    let running = tokio::spawn({
        let broker = broker.clone();
        let request = request(home.path(), &command, Some(bronto()), 30);
        async move { broker.execute_shell(request).await }
    });
    let token = read_when_written(&seen).await;
    assert!(token.starts_with("rdct_"), "{token}");
    assert_eq!(
        tokens.resolve(&token),
        Some(bronto()),
        "a running command's token"
    );

    std::fs::write(&done, "").unwrap();
    let result = running.await.unwrap().expect("command ran");
    assert_eq!(
        tokens.resolve(&token),
        None,
        "the token outlived its command"
    );
    assert!(tokens.is_empty());
    for text in [&result.stdout, &result.stderr] {
        assert!(!text.contains(&token), "{text}");
    }
    assert!(
        result.stdout.contains("stdout=[REDACTED:caller_token]"),
        "{}",
        result.stdout
    );
    assert!(
        result.stderr.contains("stderr=[REDACTED:caller_token]"),
        "{}",
        result.stderr
    );
    assert!(result.stdout.contains("old=none"), "{}", result.stdout);
}

#[tokio::test]
async fn a_timed_out_command_loses_its_token() {
    let home = tempfile::tempdir().unwrap();
    let (broker, tokens) = broker(home.path()).await;
    let seen = home.path().join("token.txt");
    let command = format!(
        "printenv {CALLER_TOKEN_ENV} > {seen}.tmp && mv {seen}.tmp {seen}; sleep 30",
        seen = seen.display()
    );
    let failed = broker
        .execute_shell(request(home.path(), &command, Some(bronto()), 1))
        .await;
    assert!(failed.is_err(), "the command did not time out");
    let token = read_when_written(&seen).await;
    assert_eq!(
        tokens.resolve(&token),
        None,
        "a timed-out command kept its token"
    );
}

#[tokio::test]
async fn an_operator_command_gets_no_token() {
    let home = tempfile::tempdir().unwrap();
    let (broker, tokens) = broker(home.path()).await;
    let result = broker
        .execute_shell(request(
            home.path(),
            &format!("echo \"token=${{{CALLER_TOKEN_ENV}:-none}}\""),
            None,
            10,
        ))
        .await
        .expect("command ran");
    assert!(result.stdout.contains("token=none"), "{}", result.stdout);
    let launch = broker
        .prepare_shell(&request(home.path(), "true", None, 10))
        .await
        .unwrap();
    assert!(launch.caller_token.is_none() && launch.env.is_empty());
    assert!(tokens.is_empty());
}

#[tokio::test]
async fn full_access_shell_can_read_runtime_state_that_standard_shell_cannot() {
    if rushdino_agent::seatbelt::shell_fence().is_none() {
        eprintln!("sandbox unavailable; policy comparison not exercised");
        return;
    }
    eprintln!("testing with {:?}", rushdino_agent::seatbelt::shell_fence());
    let home = tempfile::tempdir().unwrap();
    let (broker, _) = broker(home.path()).await;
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
    let (broker, _) = broker(home.path()).await;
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
async fn caller_token_is_issued_only_when_the_approved_launch_is_activated() {
    let home = tempfile::tempdir().unwrap();
    let (broker, tokens) = broker(home.path()).await;
    let request = request(home.path(), "true", Some(bronto()), 1);
    let launch = broker.prepare_shell(&request).await.unwrap();
    assert!(
        tokens.is_empty(),
        "preparation must not start the token lifetime"
    );
    assert!(launch.caller_token.is_none());
    let launch = broker.activate_shell(&request, launch).await.unwrap();
    let token = launch.caller_token.as_ref().unwrap().secret();
    assert_eq!(tokens.resolve(token), Some(bronto()));
    assert!(launch
        .env
        .iter()
        .any(|(name, value)| name == CALLER_TOKEN_ENV && value == token));
    drop(launch);
    assert!(tokens.is_empty());
}

#[tokio::test]
async fn caller_shell_uses_its_server_endpoint_instead_of_inherited_values() {
    let home = tempfile::tempdir().unwrap();
    let (broker, _) = broker(home.path()).await;
    let req = request(home.path(), "true", Some(bronto()), 10);
    let prepared = broker.prepare_shell(&req).await.unwrap();
    let launch = broker.activate_shell(&req, prepared).await.unwrap();
    let output = std::process::Command::new("sh")
        .args(["-c", "printf '%s:%s' \"$RUSHDINO_HOST\" \"$RUSHDINO_PORT\""])
        .env("RUSHDINO_HOST", "stale-host")
        .env("RUSHDINO_PORT", "1")
        .envs(launch.env.iter().cloned())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "127.0.0.1:45678");
    let req = request(home.path(), "true", None, 10);
    let prepared = broker.prepare_shell(&req).await.unwrap();
    let tokenless = broker.activate_shell(&req, prepared).await.unwrap();
    assert!(tokenless.env.is_empty());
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
        "127.0.0.1".to_owned(),
        45678,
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
