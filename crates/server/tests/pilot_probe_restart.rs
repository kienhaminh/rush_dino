#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use fixture::*;
use probes::*;
use rushdino_common::orchestration::{ProbeClass, ProbeTask};
use serde_json::Value;
use std::time::{Duration, Instant};

#[tokio::test]
async fn server_restart_recovers_running_probe_as_unknown_and_replays_without_relaunch() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-restart");
    let fake = fake_probe_config(home.path(), &executable, "restart", 5_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);

    let mut server = ProbeServer::start(home.path(), config.clone(), SECRET).await;
    let work = envelope();
    let (status, admitted) = server
        .request("POST", "/api/orchestration/works", work.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let path = work_path(work_id);
    let (status, report) = server
        .request(
            "GET",
            &connections_path(work_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{report}");
    let fingerprint = connection_item(&report, "fake")["contextFingerprint"]
        .as_str()
        .unwrap();
    let (status, snapshot) = server.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(status, 200, "{snapshot}");
    let command = probe_command(
        Some(work_id),
        snapshot["workVersion"].as_u64().unwrap(),
        fingerprint,
        ProbeTask::Planner,
        ProbeClass::Inference,
        Some("fixture-model"),
    );
    let (status, accepted) = server
        .request("POST", &probe_path("fake"), command.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{accepted}");
    let invocation_id = accepted["invocationId"].as_str().unwrap().to_owned();

    let started_path = fake.home.join("started");
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            server.try_wait().unwrap().is_none(),
            "server exited before restart point"
        );
        let state = sqlx::query_scalar::<_, String>(
            "SELECT state FROM orchestration_invocations WHERE invocation_id=?",
        )
        .bind(&invocation_id)
        .fetch_optional(&pool)
        .await
        .unwrap();
        if started_path.exists() && state.as_deref() == Some("running") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "probe did not reach durable running state"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(launch_count(&fake), 1);

    drop(server);
    // The fixture also exits by itself within 1.8 seconds if the server dies
    // before this release signal can be observed.
    std::fs::write(fake.home.join("release"), "exit").unwrap();
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;

    let (status, recovered_work) = restarted.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(status, 200, "{recovered_work}");
    assert_eq!(recovered_work["state"], "unknown");
    assert_eq!(recovered_work["reason"], "invocation_unresolved");
    assert_eq!(recovered_work["budget"]["attemptsConsumed"], 1);
    assert_eq!(recovered_work["budget"]["tokensReserved"], 1);
    assert_eq!(recovered_work["budget"]["tokensUnknown"], true);

    let (status, recovered_report) = restarted
        .request(
            "GET",
            &connections_path(work_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{recovered_report}");
    let recovered_item = connection_item(&recovered_report, "fake");
    assert_eq!(recovered_item["readiness"], "blocked");
    assert!(recovered_item["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason["code"] == "invocation_unresolved"));
    assert_eq!(evidence(recovered_item, &invocation_id)["state"], "unknown");

    let (status, replay) = restarted
        .request("POST", &probe_path("fake"), command.clone(), SECRET)
        .await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["receipt"], accepted["receipt"]);
    let (status, receipt) = restarted
        .request(
            "GET",
            &format!("{path}/commands/{}", command["commandId"].as_str().unwrap()),
            Value::Null,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{receipt}");
    assert_eq!(receipt["receipt"], accepted["receipt"]);

    let new_probe = probe_command(
        Some(work_id),
        recovered_work["workVersion"].as_u64().unwrap(),
        recovered_item["contextFingerprint"].as_str().unwrap(),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, blocked_probe) = restarted
        .request("POST", &probe_path("fake"), new_probe, SECRET)
        .await;
    assert_eq!(status, 409, "{blocked_probe}");
    assert_eq!(blocked_probe["error"], "work_not_waiting");

    let resume = resume_command(
        recovered_work["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, blocked_resume) = restarted
        .request("POST", &format!("{path}/commands"), resume, SECRET)
        .await;
    assert_eq!(status, 409, "{blocked_resume}");
    assert_eq!(blocked_resume["error"], "connection_not_ready");
    assert_eq!(
        launch_count(&fake),
        1,
        "receipt replay, retry and resume must never relaunch the child"
    );
}
