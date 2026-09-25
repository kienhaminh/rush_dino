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

/// Children spawned concurrently can inherit each other's pipe ends on macOS (CLOEXEC
/// is set after `pipe()`), delaying EOF; fixture-spawning tests run one at a time.
async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    SERIAL.lock().await
}

fn no_stop() -> StopSignal {
    tokio::sync::watch::channel(false).1
}

fn read_pid(path: &std::path::Path) -> u32 {
    for _ in 0..200 {
        if let Some(pid) = fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("fixture did not record {}", path.display());
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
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
        no_stop(),
        |_| async { Ok::<(), ()>(()) },
    )
    .await
}

#[tokio::test]
async fn fake_success_uses_fixed_argv_and_explicit_context() {
    let _serial = serial().await;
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
        no_stop(),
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
    let _serial = serial().await;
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
    let _serial = serial().await;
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
    let _serial = serial().await;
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
    let _serial = serial().await;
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
    let _serial = serial().await;
    let temp = TempDir::new().expect("temp dir");
    let config = config(fixture(&temp, "cat >/dev/null\nsleep 30"));
    let outcome = invoke(
        &config,
        ProbeClass::Metadata,
        ProbeTask::Planner,
        None,
        Duration::from_secs(2),
        4_096,
        no_stop(),
        |_| async { Err::<(), _>(()) },
    )
    .await;

    assert_eq!(outcome.code, "launch_record_failed");
    assert!(outcome.process_stopped);
    assert!(!outcome.effects_known);
    assert!(outcome.reply.is_none());
}

async fn call_with_stop(config: &FakeProbeConfig, stop: StopSignal) -> InvocationOutcome {
    invoke(
        config,
        ProbeClass::Metadata,
        ProbeTask::Planner,
        None,
        Duration::from_secs(4),
        4_096,
        stop,
        |_| async { Ok::<(), ()>(()) },
    )
    .await
}

#[tokio::test]
async fn raised_stop_signal_never_spawns() {
    let _serial = serial().await;
    let temp = TempDir::new().expect("temp dir");
    let marker = temp.path().join("spawned");
    let config = config(fixture(&temp, &format!("touch '{}'", marker.display())));
    let (stop, signal) = tokio::sync::watch::channel(true);
    let outcome = call_with_stop(&config, signal).await;
    drop(stop);

    assert_eq!(outcome.code, "work_cancelled");
    assert!(outcome.identity.is_none());
    assert!(outcome.process_stopped && outcome.effects_known);
    assert!(!marker.exists());
}

#[tokio::test]
async fn stop_request_kills_worker_and_descendant_through_the_group() {
    let _serial = serial().await;
    let temp = TempDir::new().expect("temp dir");
    let descendant = temp.path().join("descendant.pid");
    let script = format!("sleep 5 &\necho $! > '{}'\nwait", descendant.display());
    let config = config(fixture(&temp, &script));
    let (stop, signal) = tokio::sync::watch::channel(false);
    let path = descendant.clone();
    let requester = tokio::spawn(async move {
        let pid = tokio::task::spawn_blocking(move || read_pid(&path))
            .await
            .unwrap();
        stop.send(true).unwrap();
        pid
    });
    let outcome = call_with_stop(&config, signal).await;
    let pid = requester.await.unwrap();

    assert_eq!(outcome.code, STOP_REQUESTED);
    assert!(outcome.process_stopped, "worker and descendant are reaped");
    assert!(!outcome.effects_known);
    let worker = outcome.identity.expect("launched identity");
    assert!(worker.start_marker.is_some());
    assert!(!alive(worker.pid) && !alive(pid));
}

#[tokio::test]
async fn escaped_descendant_keeps_the_tree_unknown() {
    let _serial = serial().await;
    let temp = TempDir::new().expect("temp dir");
    let escaped = temp.path().join("escaped.pid");
    let script = format!(
        "perl -MPOSIX -e 'POSIX::setsid(); open(my $f, \">\", \"{}\"); print $f $$; close($f); sleep 5' &\nwait",
        escaped.display()
    );
    let config = config(fixture(&temp, &script));
    let (stop, signal) = tokio::sync::watch::channel(false);
    let path = escaped.clone();
    let requester = tokio::spawn(async move {
        let pid = tokio::task::spawn_blocking(move || read_pid(&path))
            .await
            .unwrap();
        stop.send(true).unwrap();
        pid
    });
    let outcome = call_with_stop(&config, signal).await;
    let pid = requester.await.unwrap();

    assert_eq!(outcome.code, STOP_REQUESTED);
    assert!(
        !outcome.process_stopped,
        "an escaped descendant is reported"
    );
    assert!(alive(pid), "escaped process is never signaled by PID");
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

#[tokio::test]
async fn recorded_group_is_signaled_only_with_a_matching_start_marker() {
    let _serial = serial().await;
    use std::os::unix::process::CommandExt;
    let mut child = std::process::Command::new("sleep")
        .arg("5")
        .process_group(0)
        .spawn()
        .expect("spawn sleep");
    let pid = child.id();
    let marker = proc_table::start_marker(pid).expect("start marker");

    assert_eq!(
        stop_recorded_group(pid, Some("not-the-same-start")).await,
        Err("process_ownership_unverifiable")
    );
    assert_eq!(
        stop_recorded_group(pid, None).await,
        Err("process_ownership_unverifiable")
    );
    assert!(
        child.try_wait().unwrap().is_none(),
        "mismatch sends no signal"
    );

    let reaper = std::thread::spawn(move || child.wait());
    assert_eq!(stop_recorded_group(pid, Some(&marker)).await, Ok(()));
    assert!(!reaper.join().unwrap().unwrap().success());
    assert_eq!(stop_recorded_group(pid, Some(&marker)).await, Ok(()));
}

#[tokio::test]
async fn leaderless_recorded_group_is_reported_never_signaled() {
    use std::os::unix::process::CommandExt;
    let _serial = serial().await;
    let temp = TempDir::new().expect("temp dir");
    let orphan = temp.path().join("orphan.pid");
    // The leader exits and is reaped; its descendant keeps the group alive. After a
    // restart gap this is indistinguishable from a reused PID's group.
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("sleep 5 & echo $! > '{}'", orphan.display()))
        .process_group(0)
        .spawn()
        .expect("spawn leader");
    let leader = status.id();
    let mut status = status;
    assert!(status.wait().expect("reap leader").success());
    let orphan_pid = read_pid(&orphan);

    assert_eq!(
        stop_recorded_group(leader, None).await,
        Err("process_ownership_unverifiable")
    );
    assert!(alive(orphan_pid), "a leaderless group is never signaled");
    unsafe { libc::kill(-(leader as i32), libc::SIGKILL) };
}
