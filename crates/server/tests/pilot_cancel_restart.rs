#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_planning.rs"]
mod planning;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use fixture::*;
use planning::{alive, cancel_body, fixture_pid, wait_for_file, wait_gone};
use probes::*;
use rushdino_common::orchestration::{ProbeClass, ProbeTask};
use serde_json::Value;
use std::time::{Duration, Instant};

struct Started {
    server: ProbeServer,
    config: rushdino_common::AppConfig,
    fake: rushdino_common::FakeProbeConfig,
    work_id: String,
    barriers: std::path::PathBuf,
}

/// Admit, qualify and resume a Work whose fixture planner runs a worker and descendant.
async fn planning_tree(home: &std::path::Path) -> Started {
    let executable = write_probe_executable(home, "planner-tree");
    let fake = fake_probe_config(home, &executable, "plan-tree", 20_000);
    let barriers = home.join("barriers");
    std::fs::create_dir_all(&barriers).unwrap();
    let mut config = fixture::config(home);
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    config
        .orchestration
        .pilot
        .as_mut()
        .unwrap()
        .test_barrier_dir = Some(barriers.clone());
    let server = ProbeServer::start(home, config.clone(), SECRET).await;
    let work = envelope();
    let (status, admitted) = server
        .request("POST", "/api/orchestration/works", work.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{admitted}");
    let work_id = work["workId"].as_str().unwrap().to_owned();
    qualify(&server, &work_id).await;
    let (_, current) = server
        .request("GET", &work_path(&work_id), Value::Null, SECRET)
        .await;
    let resume = resume_command(
        current["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, accepted) = server
        .request(
            "POST",
            &format!("{}/commands", work_path(&work_id)),
            resume,
            SECRET,
        )
        .await;
    assert_eq!(status, 202, "{accepted}");
    wait_for_file(&fake.home.join("plan-started")).await;
    Started {
        server,
        config,
        fake,
        work_id,
        barriers,
    }
}

async fn qualify(server: &ProbeServer, work_id: &str) {
    for class in PROBE_CLASSES {
        let (_, work) = server
            .request("GET", &work_path(work_id), Value::Null, SECRET)
            .await;
        let (_, report) = server
            .request(
                "GET",
                &connections_path(work_id, ProbeTask::Planner),
                Value::Null,
                SECRET,
            )
            .await;
        let command = probe_command(
            Some(work_id),
            work["workVersion"].as_u64().unwrap(),
            connection_item(&report, "fake")["contextFingerprint"]
                .as_str()
                .unwrap(),
            ProbeTask::Planner,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        );
        let (status, accepted) = server
            .request("POST", &probe_path("fake"), command, SECRET)
            .await;
        assert_eq!(status, 202, "{accepted}");
        let id = accepted["invocationId"].as_str().unwrap().to_owned();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, report) = server
                .request(
                    "GET",
                    &connections_path(work_id, ProbeTask::Planner),
                    Value::Null,
                    SECRET,
                )
                .await;
            if evidence(connection_item(&report, "fake"), &id)["state"] == "completed" {
                break;
            }
            assert!(Instant::now() < deadline, "probe {id} did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

async fn wait_state(server: &ProbeServer, work_id: &str, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, work) = server
            .request("GET", &work_path(work_id), Value::Null, SECRET)
            .await;
        if done(&work) {
            return work;
        }
        assert!(Instant::now() < deadline, "Work did not settle: {work}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Crash the server right after the cancel fence commits, before any signal.
async fn crash_after_fence(started: &mut Started, body: &Value) {
    let path = format!("{}/commands", work_path(&started.work_id));
    std::fs::write(started.barriers.join("crash-after-cancel-fence"), "").unwrap();
    let _ = started
        .server
        .try_request("POST", &path, body.clone(), SECRET)
        .await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while started.server.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "server did not crash");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    std::fs::remove_file(started.barriers.join("crash-after-cancel-fence")).unwrap();
}

async fn pool(home: &std::path::Path) -> sqlx::SqlitePool {
    rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .unwrap()
}

#[tokio::test]
async fn crash_after_fence_continues_cleanup_on_restart_and_replay_keeps_the_receipt() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let mut started = planning_tree(home.path()).await;
    let worker = fixture_pid(&started.fake, "worker.pid").await;
    let descendant = fixture_pid(&started.fake, "descendant.pid").await;
    let body = cancel_body();
    crash_after_fence(&mut started, &body).await;

    // The fence and receipt are durable, but no signal was ever sent.
    let db = pool(home.path()).await;
    let receipt: Option<String> = sqlx::query_scalar(
        "SELECT response_json FROM orchestration_command_receipts WHERE command_id=?",
    )
    .bind(body["commandId"].as_str().unwrap())
    .fetch_optional(&db)
    .await
    .unwrap();
    let receipt: Value = serde_json::from_str(&receipt.expect("receipt committed")).unwrap();
    assert!(alive(worker) && alive(descendant), "crash sent no signal");
    db.close().await;

    let Started {
        config, work_id, ..
    } = started;
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;
    let work = wait_state(&restarted, &work_id, |w| w["state"] == "cancelled").await;
    assert_eq!(work["cancellation"]["cleanupState"], "completed", "{work}");
    assert!(wait_gone(worker).await, "verified orphan worker is stopped");
    assert!(
        wait_gone(descendant).await,
        "its group descendant is stopped"
    );
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "failed", "{attempt}");
    assert_eq!(work["budget"]["tokensUnknown"], true, "never refunded");

    let (status, replay) = restarted
        .request(
            "POST",
            &format!("{}/commands", work_path(&work_id)),
            body,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["receipt"], receipt["receipt"]);
}

#[tokio::test]
async fn unverifiable_process_identity_is_reported_unknown_and_never_signaled() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let mut started = planning_tree(home.path()).await;
    let worker = fixture_pid(&started.fake, "worker.pid").await;
    crash_after_fence(&mut started, &cancel_body()).await;

    // Simulate PID reuse: the recorded start marker no longer names the live process.
    let db = pool(home.path()).await;
    sqlx::query("DROP TRIGGER orchestration_invocation_start_marker_immutable")
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE orchestration_invocations SET process_start_marker='reused' WHERE class='planning'",
    )
    .execute(&db)
    .await
    .unwrap();
    db.close().await;

    let Started {
        config, work_id, ..
    } = started;
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;
    let work = wait_state(&restarted, &work_id, |w| {
        w["cancellation"]["cleanupState"] == "unknown"
    })
    .await;
    assert_eq!(work["state"], "unknown", "{work}");
    assert_eq!(
        work["cancellation"]["outcomeCode"],
        "process_ownership_unverifiable"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(alive(worker), "an unverified PID is never signaled");
    unsafe { libc::kill(-worker, libc::SIGKILL) };
}

#[tokio::test]
async fn restart_after_policy_revocation_fences_and_stops_the_interrupted_launch() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let Started {
        server,
        mut config,
        fake,
        work_id,
        ..
    } = planning_tree(home.path()).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    let descendant = fixture_pid(&fake, "descendant.pid").await;
    drop(server);
    assert!(alive(worker), "a server crash leaves the orphan running");

    // The operator removes the connection from the workspace policy before restart.
    add_unconfigured_fake(&mut config, "other");
    config.orchestration.pilot.as_mut().unwrap().workspaces[0].connection_profile_ids =
        vec!["other".to_owned()];
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;
    let work = wait_state(&restarted, &work_id, |w| w["state"] == "cancelled").await;
    assert_eq!(work["reason"], "connection_policy_revoked", "{work}");
    assert_eq!(work["cancellation"]["kind"], "policy_revoked");
    assert!(wait_gone(worker).await && wait_gone(descendant).await);
    assert_eq!(planner_launch_count(&fake), 1);
}

/// Restart tests share one process; serialize fixture spawning (see support/pilot_planning.rs).
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
