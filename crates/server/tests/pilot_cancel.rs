#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_planning.rs"]
mod planning;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use axum::http::StatusCode;
use fixture::request;
use planning::*;
use probes::{planner_launch_count, work_path};
use serde_json::Value;
use std::time::Duration;

async fn cancel(app: axum::Router, work_id: &str, body: Value) -> (StatusCode, Value) {
    request(
        app,
        "POST",
        &format!("{}/commands", work_path(work_id)),
        body,
    )
    .await
}

async fn start_planning(app: &axum::Router, work_id: &str) {
    let work = snapshot(app.clone(), work_id).await;
    let (status, accepted) = resume(app.clone(), work_id, resume_body(&work)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
}

async fn pool(home: &std::path::Path) -> sqlx::SqlitePool {
    rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .unwrap()
}

fn barriers(dir: std::path::PathBuf) -> impl FnOnce(&mut rushdino_common::AppConfig) {
    move |config| {
        config
            .orchestration
            .pilot
            .as_mut()
            .unwrap()
            .test_barrier_dir = Some(dir);
    }
}

#[tokio::test]
async fn cancel_stops_the_running_worker_and_descendant_before_reporting_cancelled() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-tree").await;
    start_planning(&app, &work_id).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    let descendant = fixture_pid(&fake, "descendant.pid").await;
    wait_for_file(&fake.home.join("plan-started")).await;
    assert!(alive(worker) && alive(descendant));

    let body = cancel_body();
    let (status, accepted) = cancel(app.clone(), &work_id, body.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["receipt"]["operation"], "cancel");
    assert_eq!(accepted["state"], "cancelling", "{accepted}");
    assert_eq!(accepted["cancellation"]["kind"], "user");

    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "cancelling").await;
    assert_eq!(work["state"], "cancelled", "{work}");
    assert_eq!(work["reason"], "user_cancelled");
    assert_eq!(work["cancellation"]["cleanupState"], "completed");
    assert!(!alive(worker), "owned worker is reaped");
    assert!(
        wait_gone(descendant).await,
        "descendant in the group is stopped"
    );
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "failed", "{attempt}");
    assert_eq!(attempt["outcomeCode"], "work_cancelled");
    assert!(work["revisionId"].is_null(), "no revision after cancel");
    // Stopped mid-run: usage is unknown, so the reservation is held, never refunded.
    let budget = &work["budget"];
    assert_eq!(budget["activeProcesses"], 0);
    assert_eq!(budget["tokensUnknown"], true);
    assert_eq!(budget["tokensReserved"], attempt["tokenLimit"]);

    // Exact replay returns the receipt; a new command ID reports the same fence.
    let (status, replay) = cancel(app.clone(), &work_id, body).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["receipt"], accepted["receipt"]);
    let (status, again) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{again}");
    assert_eq!(again["state"], "cancelled");
    assert_eq!(
        again["cancellation"]["fencedAt"],
        accepted["cancellation"]["fencedAt"]
    );

    // Neither a resume nor any new command ID reopens the fenced Work.
    let after = snapshot(app.clone(), &work_id).await;
    let (status, blocked) = resume(app.clone(), &work_id, resume_body(&after)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"], "work_cancelled");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(planner_launch_count(&fake), 1);
}

#[tokio::test]
async fn cancel_committed_between_intent_and_spawn_never_launches() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("barriers");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("planning-before-launch.hold"), "").unwrap();
    let Planned { app, fake, work_id } =
        qualified_work_with(home.path(), "plan-tree", barriers(dir.clone())).await;
    start_planning(&app, &work_id).await;
    wait_for_file(&dir.join("planning-before-launch.reached")).await;
    let planning = snapshot(app.clone(), &work_id).await;
    assert_eq!(planning["state"], "planning", "intent is committed");

    let (status, accepted) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["state"], "cancelling");
    std::fs::remove_file(dir.join("planning-before-launch.hold")).unwrap();

    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] == "cancelled").await;
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "no_launch", "{attempt}");
    assert_eq!(attempt["outcomeCode"], "work_cancelled");
    assert_eq!(attempt["processRecorded"], false);
    assert_eq!(work["budget"]["tokensReserved"], 0, "no-launch releases");
    assert_eq!(planner_launch_count(&fake), 0, "no launch after the fence");
}

#[tokio::test]
async fn cancel_waits_for_the_launch_window_then_cleans_up_the_launched_child() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("barriers");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("planning-after-spawn.hold"), "").unwrap();
    let Planned { app, fake, work_id } =
        qualified_work_with(home.path(), "plan-tree", barriers(dir.clone())).await;
    start_planning(&app, &work_id).await;
    wait_for_file(&dir.join("planning-after-spawn.reached")).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    let descendant = fixture_pid(&fake, "descendant.pid").await;

    // The child exists but its identity is not durable: cancel must wait for the window.
    let (cancel_app, cancel_work) = (app.clone(), work_id.clone());
    let pending =
        tokio::spawn(async move { cancel(cancel_app, &cancel_work, cancel_body()).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !pending.is_finished(),
        "cancel is excluded from the launch window"
    );
    let db = pool(home.path()).await;
    let fenced: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_cancellations)")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(!fenced);
    std::fs::remove_file(dir.join("planning-after-spawn.hold")).unwrap();

    let (status, accepted) = pending.await.unwrap();
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "cancelling").await;
    assert_eq!(work["state"], "cancelled", "{work}");
    assert_eq!(work["planning"]["attempts"][0]["processRecorded"], true);
    assert!(!alive(worker));
    assert!(wait_gone(descendant).await);
    assert_eq!(planner_launch_count(&fake), 1);
}

#[tokio::test]
async fn failed_cancel_transaction_leaves_no_fence_receipt_or_signal() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-tree").await;
    start_planning(&app, &work_id).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    wait_for_file(&fake.home.join("plan-started")).await;
    let db = pool(home.path()).await;
    sqlx::query("CREATE TRIGGER inject_cancel_failure BEFORE INSERT ON orchestration_cancellations BEGIN SELECT RAISE(ABORT, 'injected'); END")
        .execute(&db).await.unwrap();

    let body = cancel_body();
    let (status, failed) = cancel(app.clone(), &work_id, body.clone()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{failed}");
    let command_id = body["commandId"].as_str().unwrap();
    let (status, _) = request(
        app.clone(),
        "GET",
        &format!("{}/commands/{command_id}", work_path(&work_id)),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no receipt");
    let work = snapshot(app.clone(), &work_id).await;
    assert!(work["cancellation"].is_null(), "no fence: {work}");
    assert_eq!(work["state"], "planning");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(alive(worker), "no signal without a committed fence");

    sqlx::query("DROP TRIGGER inject_cancel_failure")
        .execute(&db)
        .await
        .unwrap();
    let (status, accepted) = cancel(app.clone(), &work_id, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "cancelling").await;
    assert_eq!(work["state"], "cancelled", "{work}");
    assert!(!alive(worker));
}

#[tokio::test]
async fn escaped_descendant_leaves_the_cancel_unknown_instead_of_cancelled() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-escape").await;
    start_planning(&app, &work_id).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    let escaped = fixture_pid(&fake, "descendant.pid").await;
    wait_for_file(&fake.home.join("plan-started")).await;

    let (status, accepted) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "cancelling").await;
    assert_eq!(work["state"], "unknown", "{work}");
    assert_eq!(work["cancellation"]["cleanupState"], "unknown");
    assert_eq!(work["cancellation"]["outcomeCode"], "process_tree_unknown");
    assert_eq!(work["planning"]["attempts"][0]["state"], "unknown");
    assert!(!alive(worker), "the owned group is still stopped");
    assert!(
        alive(escaped),
        "an escaped process is reported, never guessed"
    );
    unsafe { libc::kill(escaped, libc::SIGKILL) };
}

#[tokio::test]
async fn cancel_without_a_launch_is_immediate_and_closes_every_later_launch() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "ready").await;
    let before = snapshot(app.clone(), &work_id).await;
    assert_eq!(before["state"], "waiting_for_connection");

    let (status, accepted) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["state"], "cancelled");
    assert_eq!(accepted["cancellation"]["cleanupState"], "completed");
    let (status, blocked) = resume(app.clone(), &work_id, resume_body(&before)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"], "work_cancelled");
    let types = event_types(&events(app.clone(), &work_id).await);
    assert!(types.ends_with(&["cancel_requested".into(), "work_cancelled".into()]));
    assert_eq!(planner_launch_count(&fake), 0);

    let mut invalid = cancel_body();
    invalid["expectedWorkVersion"] = serde_json::json!(1);
    let (status, rejected) = cancel(app.clone(), &work_id, invalid).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{rejected}");
}

#[tokio::test]
async fn deadline_expiry_stops_the_running_tree_and_fails_without_refunding_usage() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work_with(home.path(), "plan-tree", |config| {
        probes::set_budget_limits(config, 30, 100, 4);
    })
    .await;
    start_planning(&app, &work_id).await;
    let worker = fixture_pid(&fake, "worker.pid").await;
    let descendant = fixture_pid(&fake, "descendant.pid").await;

    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "planning").await;
    assert_eq!(work["state"], "failed", "{work}");
    assert_eq!(work["reason"], "budget_exhausted");
    assert_eq!(work["cancellation"]["kind"], "deadline_expired");
    assert_eq!(work["cancellation"]["cleanupState"], "completed");
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "failed", "{attempt}");
    assert_eq!(attempt["outcomeCode"], "execution_timeout");
    assert!(!alive(worker));
    assert!(
        wait_gone(descendant).await,
        "deadline takes the same stop path"
    );
    assert_eq!(work["budget"]["tokensUnknown"], true);
    assert_eq!(work["budget"]["tokensReserved"], attempt["tokenLimit"]);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        planner_launch_count(&fake),
        1,
        "no launch after the deadline"
    );
}

#[tokio::test]
async fn cancel_concludes_a_work_whose_timed_out_tree_is_already_stopped() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work_with(home.path(), "plan-tree", |config| {
        let pilot = config.orchestration.pilot.as_mut().unwrap();
        if let Some(rushdino_common::PilotConnectionProfile::Fake {
            probe: Some(probe), ..
        }) = pilot
            .connection_profiles
            .iter_mut()
            .find(|p| p.id() == "fake")
        {
            probe.timeout_ms = 1_500;
        }
    })
    .await;
    start_planning(&app, &work_id).await;
    let descendant = fixture_pid(&fake, "descendant.pid").await;
    let timed_out = wait_for_work(app.clone(), &work_id, |w| w["state"] != "planning").await;
    assert_eq!(timed_out["state"], "unknown", "{timed_out}");
    assert!(timed_out["cancellation"].is_null());
    assert!(wait_gone(descendant).await);

    // The owner proved the tree stopped; only usage is unknown, so cancel can conclude.
    let (status, accepted) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["state"], "cancelled", "{accepted}");
    let work = snapshot(app.clone(), &work_id).await;
    assert_eq!(work["cancellation"]["cleanupState"], "completed");
    assert_eq!(
        work["budget"]["tokensUnknown"], true,
        "usage is still unknown"
    );
    assert_eq!(work["budget"]["activeProcesses"], 0);
}

#[tokio::test]
async fn cancel_stops_a_running_probe_on_the_work() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let executable = probes::write_probe_executable(home.path(), "probe-slow");
    let slow = probes::fake_probe_config(home.path(), &executable, "slow", 10_000);
    let mut config = fixture::config(home.path());
    probes::setup_fake_profile(&mut config, "fake", slow.clone());
    probes::set_budget_limits(&mut config, 30, 100, 300);
    let app =
        support::build_test_app(home.path(), config, fixture::credentials(fixture::SECRET)).await;
    let work = fixture::envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap().to_owned();
    let current = snapshot(app.clone(), &work_id).await;
    let (_, report) = request(
        app.clone(),
        "GET",
        &probes::connections_path(&work_id, rushdino_common::orchestration::ProbeTask::Planner),
        Value::Null,
    )
    .await;
    let command = probes::probe_command(
        Some(&work_id),
        current["workVersion"].as_u64().unwrap(),
        probes::connection_item(&report, "fake")["contextFingerprint"]
            .as_str()
            .unwrap(),
        rushdino_common::orchestration::ProbeTask::Planner,
        rushdino_common::orchestration::ProbeClass::Metadata,
        None,
    );
    let (status, accepted) =
        request(app.clone(), "POST", &probes::probe_path("fake"), command).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    wait_for_file(&slow.home.join("started")).await;

    let (status, cancelled) = cancel(app.clone(), &work_id, cancel_body()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{cancelled}");
    let work = wait_for_work(app.clone(), &work_id, |w| w["state"] != "cancelling").await;
    assert_eq!(work["state"], "cancelled", "{work}");
    let db = pool(home.path()).await;
    let (state, result): (String, String) = sqlx::query_as(
        "SELECT state,result_json FROM orchestration_invocations WHERE invocation_id=?",
    )
    .bind(accepted["invocationId"].as_str().unwrap())
    .fetch_one(&db)
    .await
    .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(state, "completed");
    assert_eq!(result["code"], "stop_requested");
    assert_eq!(result["processStopped"], true);
    assert_eq!(work["budget"]["activeProcesses"], 0);
}
