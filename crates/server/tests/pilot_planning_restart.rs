#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use fixture::*;
use probes::*;
use rushdino_common::orchestration::{ProbeClass, ProbeTask};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

async fn qualify(server: &ProbeServer, work_id: &str) -> Value {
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
    let (_, report) = server
        .request(
            "GET",
            &connections_path(work_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    let item = connection_item(&report, "fake").clone();
    assert_eq!(item["readiness"], "ready", "{item}");
    item
}

async fn start(
    home: &std::path::Path,
    mode: &str,
) -> (
    ProbeServer,
    rushdino_common::AppConfig,
    rushdino_common::FakeProbeConfig,
    String,
) {
    let executable = write_probe_executable(home, &format!("planner-{mode}"));
    let fake = fake_probe_config(home, &executable, mode, 5_000);
    let mut config = fixture::config(home);
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let server = ProbeServer::start(home, config.clone(), SECRET).await;
    let work = envelope();
    let (status, admitted) = server
        .request("POST", "/api/orchestration/works", work.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{admitted}");
    (
        server,
        config,
        fake,
        work["workId"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn restart_after_planner_intent_stays_unknown_and_is_never_redispatched() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let (mut server, config, fake, work_id) = start(home.path(), "plan-hold").await;
    qualify(&server, &work_id).await;
    let path = work_path(&work_id);
    let (_, work) = server.request("GET", &path, Value::Null, SECRET).await;
    let resume = resume_command(
        work["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, accepted) = server
        .request("POST", &format!("{path}/commands"), resume.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{accepted}");

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    wait_until(
        || async {
            let state: Option<String> = sqlx::query_scalar(
                "SELECT state FROM orchestration_invocations WHERE class='planning'",
            )
            .fetch_optional(&pool)
            .await
            .unwrap();
            fake.home.join("plan-started").exists() && state.as_deref() == Some("running")
        },
        Duration::from_secs(10),
        "planner running with durable identity",
    )
    .await;
    assert!(server.try_wait().unwrap().is_none());
    drop(server);
    std::fs::write(fake.home.join("plan-release"), "exit").unwrap();
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;

    let (status, recovered) = restarted.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(status, 200, "{recovered}");
    assert_eq!(recovered["state"], "unknown", "{recovered}");
    assert_eq!(recovered["reason"], "invocation_unresolved");
    assert!(recovered["revisionId"].is_null());
    let attempt = &recovered["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "unknown");
    assert_eq!(attempt["outcomeCode"], "unknown_after_restart");
    assert_eq!(attempt["launchState"], "unknown");
    assert_eq!(attempt["processRecorded"], true);
    let budget = &recovered["budget"];
    assert_eq!(budget["planningAttemptsConsumed"], 1);
    assert_eq!(budget["tokensUnknown"], true);
    assert_eq!(
        budget["tokensReserved"], attempt["tokenLimit"],
        "unknown planning usage keeps its full reservation"
    );

    // Exact replay returns the receipt; a new command cannot bypass the unknown intent.
    let (status, replay) = restarted
        .request("POST", &format!("{path}/commands"), resume, SECRET)
        .await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["receipt"], accepted["receipt"]);
    let fresh = resume_command(
        recovered["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, blocked) = restarted
        .request("POST", &format!("{path}/commands"), fresh, SECRET)
        .await;
    assert_eq!(status, 409, "{blocked}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        planner_launch_count(&fake),
        1,
        "no silent redispatch after intent"
    );
}

#[tokio::test]
async fn restart_after_resume_commit_before_intent_dispatches_exactly_once() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let (server, config, fake, work_id) = start(home.path(), "ready").await;
    let ready = qualify(&server, &work_id).await;
    drop(server);

    // Fault injection: the resume transaction committed its binding and queued state,
    // then the process died before dispatch wrote any planning intent.
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let (owner,): (String,) =
        sqlx::query_as("SELECT owner_id FROM orchestration_works WHERE work_id=?")
            .bind(&work_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO orchestration_work_bindings(binding_id,owner_id,work_id,command_id,task,connection_id,context_fingerprint,evidence_ids_json,requested_model,created_at) VALUES('bind_injected',?,?,?,'planner','fake',?,?,'fixture-model',strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&owner)
        .bind(&work_id)
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(ready["contextFingerprint"].as_str().unwrap())
        .bind(json!(ready["qualifiedEvidenceIds"]).to_string())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE orchestration_works SET state='queued',reason='connection_ready' WHERE work_id=?",
    )
    .bind(&work_id)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    assert_eq!(planner_launch_count(&fake), 0);

    let restarted = ProbeServer::start(home.path(), config.clone(), SECRET).await;
    let path = work_path(&work_id);
    let deadline = Instant::now() + Duration::from_secs(10);
    let work = loop {
        let (_, work) = restarted.request("GET", &path, Value::Null, SECRET).await;
        if work["revisionId"].is_string() && work["state"] == "waiting_for_connection" {
            break work;
        }
        assert!(
            Instant::now() < deadline,
            "startup dispatch did not plan: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(work["reason"], "code_connection_not_ready");
    assert_eq!(work["planning"]["attempts"].as_array().unwrap().len(), 1);
    drop(restarted);

    // A further restart finds an admitted revision and never plans again.
    let again = ProbeServer::start(home.path(), config, SECRET).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_, after) = again.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(after["revisionId"], work["revisionId"]);
    assert_eq!(planner_launch_count(&fake), 1);
}

/// Restart tests share one process; serialize fixture spawning (see support/pilot_planning.rs).
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
