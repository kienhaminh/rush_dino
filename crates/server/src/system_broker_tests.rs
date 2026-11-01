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
    caller::Caller,
    caller_tokens::{CallerTokens, CALLER_TOKEN_ENV},
    ShellExecRequest, SystemBroker,
};

use super::LocalSystemBroker;

async fn broker(home: &Path) -> (LocalSystemBroker, Arc<CallerTokens>) {
    let pool = rushdino_common::db::open_and_migrate(&home.join("data.db"))
        .await
        .expect("open db");
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load(pool.clone(), 3)
            .await
            .expect("safety"),
    );
    let runtime = Arc::new(rushdino_agent::AgentRuntime::new(Arc::new(pool)));
    let tokens = runtime.caller_tokens().clone();
    let broker = LocalSystemBroker::new(
        crate::input_request_gate::InputRequestGate::new(),
        runtime,
        safety,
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
        command: command.to_owned(),
        workspace: home.to_path_buf(),
        runtime_home: home.join("runtime"),
        writable: Vec::new(),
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
        project: Some("p1".into()),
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
