use super::*;
use rushdino_common::orchestration::{
    FakeProbeConfig, FixtureModel, ProbeCapability, ProbeClass, ProbeOutcome, ProbeReply, ProbeTask,
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};
use tempfile::TempDir;

fn fixture(temp: &TempDir, body: &str) -> PathBuf {
    let path = temp.path().join("fake-probe");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fixture");
    let mut permissions = fs::metadata(&path).expect("fixture metadata").permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&path, permissions).expect("make fixture executable");
    path
}

fn config(executable: PathBuf) -> FakeProbeConfig {
    FakeProbeConfig {
        executable,
        home: PathBuf::from("/tmp"),
        config_dir: PathBuf::from("/tmp/fake-config"),
        path: vec![PathBuf::from("/bin"), PathBuf::from("/usr/bin")],
        account_id: "fixture-account".into(),
        keychain_scope: "fixture-scope".into(),
        version: "1".into(),
        allowed_classes: vec![ProbeClass::Metadata],
        timeout_ms: 5_000,
        max_output_bytes: 4_096,
        freshness_seconds: 60,
        setup_budget_id: "fixture-budget".into(),
    }
}

fn reply_json(outcome: ProbeOutcome, model: Option<FixtureModel>) -> String {
    serde_json::to_string(&ProbeReply {
        protocol_version: 1,
        outcome,
        effective_model: model,
        actual_tokens: Some(2),
        actual_cost_usd: Some(0.0),
        capabilities: vec![ProbeCapability::Lifecycle],
    })
    .expect("serialize protocol reply")
}

async fn call(
    config: &FakeProbeConfig,
    timeout: Duration,
    output_limit: usize,
) -> InvocationOutcome {
    invoke(
        config,
        ProbeClass::Metadata,
        ProbeTask::Planner,
        None,
        timeout,
        output_limit,
        |_| async { Ok::<(), ()>(()) },
    )
    .await
}

#[tokio::test]
async fn fake_success_uses_fixed_argv_and_explicit_context() {
    let temp = TempDir::new().expect("temp dir");
    let reply = reply_json(ProbeOutcome::Supported, Some(FixtureModel::Fixture));
    let script = format!(
        "[ \"$1\" = '--rushdino-probe-v1' ] || exit 3\n\
         [ \"$2\" = 'metadata' ] || exit 4\n\
         [ \"$HOME\" = '/tmp' ] || exit 5\n\
         [ \"$XDG_CONFIG_HOME\" = '/tmp/fake-config' ] || exit 6\n\
         [ \"$RUSHDINO_FIXTURE_ACCOUNT_ID\" = 'fixture-account' ] || exit 7\n\
         [ \"$RUSHDINO_FIXTURE_KEYCHAIN_SCOPE\" = 'fixture-scope' ] || exit 8\n\
         cat >/dev/null\n\
         printf '%s' '{reply}'"
    );
    let config = config(fixture(&temp, &script));
    let outcome = invoke(
        &config,
        ProbeClass::Metadata,
        ProbeTask::Planner,
        Some("fixture-model"),
        Duration::from_secs(2),
        4_096,
        |_| async { Ok::<(), ()>(()) },
    )
    .await;

    assert_eq!(outcome.code, "probe_supported");
    assert!(outcome.process_stopped && outcome.effects_known);
    assert!(outcome
        .identity
        .as_ref()
        .is_some_and(|identity| { identity.pid > 0 && !identity.invocation_token.is_empty() }));
    assert_eq!(
        outcome.reply.expect("sanitized reply").outcome,
        ProbeOutcome::Supported
    );
}

#[tokio::test]
async fn exit_zero_refusal_is_not_success() {
    let temp = TempDir::new().expect("temp dir");
    let reply = reply_json(ProbeOutcome::Refuted, None);
    let script = format!("cat >/dev/null\nprintf '%s' '{reply}'");
    let outcome = call(
        &config(fixture(&temp, &script)),
        Duration::from_secs(2),
        4_096,
    )
    .await;

    assert_eq!(outcome.code, "probe_refuted");
    assert_eq!(outcome.reply.expect("reply").outcome, ProbeOutcome::Refuted);
}

#[tokio::test]
async fn stderr_is_drained_and_never_returned() {
    let temp = TempDir::new().expect("temp dir");
    let reply = reply_json(ProbeOutcome::Supported, Some(FixtureModel::Fixture));
    let script = format!(
        "cat >/dev/null\nprintf '%s' 'SENTINEL_SECRET_DIAGNOSTIC' >&2\nprintf '%s' '{reply}'"
    );
    let outcome = call(
        &config(fixture(&temp, &script)),
        Duration::from_secs(2),
        4_096,
    )
    .await;
    let sanitized = format!("{outcome:?}");

    assert_eq!(outcome.code, "probe_supported");
    assert!(!sanitized.contains("SENTINEL_SECRET_DIAGNOSTIC"));
}

#[tokio::test]
async fn oversized_output_is_drained_but_never_parsed() {
    let temp = TempDir::new().expect("temp dir");
    let outcome = call(
        &config(fixture(
            &temp,
            "cat >/dev/null\ni=0; while [ $i -lt 1000 ]; do printf x; i=$((i + 1)); done",
        )),
        Duration::from_secs(2),
        64,
    )
    .await;

    assert_eq!(outcome.code, "output_limit_exceeded");
    assert!(outcome.reply.is_none());
    assert!(outcome.process_stopped);
}

#[tokio::test]
async fn timeout_kills_and_reaps_the_owned_process_group() {
    let temp = TempDir::new().expect("temp dir");
    let descendant_pid = temp.path().join("descendant.pid");
    let script = format!("sleep 30 &\necho $! > '{}'\nwait", descendant_pid.display());
    let outcome = call(
        &config(fixture(&temp, &script)),
        Duration::from_secs(2),
        4_096,
    )
    .await;

    assert_eq!(outcome.code, "execution_timeout");
    assert!(outcome.reply.is_none());
    assert!(
        outcome.process_stopped,
        "owned process group should be gone"
    );
    let pid: i32 = fs::read_to_string(descendant_pid)
        .expect("fixture started descendant")
        .trim()
        .parse()
        .expect("descendant pid");
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "descendant must be gone");
}

#[tokio::test]
async fn callback_failure_stops_child_and_keeps_effects_unknown() {
    let temp = TempDir::new().expect("temp dir");
    let config = config(fixture(&temp, "cat >/dev/null\nsleep 30"));
    let outcome = invoke(
        &config,
        ProbeClass::Metadata,
        ProbeTask::Planner,
        None,
        Duration::from_secs(2),
        4_096,
        |_| async { Err::<(), _>(()) },
    )
    .await;

    assert_eq!(outcome.code, "launch_record_failed");
    assert!(outcome.process_stopped);
    assert!(!outcome.effects_known);
    assert!(outcome.reply.is_none());
}
