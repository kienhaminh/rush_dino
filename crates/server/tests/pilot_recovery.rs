#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use fixture::*;
use probes::*;
use rushdino_common::orchestration::{PlanV1, ProbeClass, ProbeTask};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    let (_, report) = server
        .request(
            "GET",
            &connections_path(work_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    let item = connection_item(&report, "fake");
    assert_eq!(item["readiness"], "ready", "{item}");
}

async fn setup(
    home: &std::path::Path,
    mode: &str,
    with_barriers: bool,
) -> (
    ProbeServer,
    rushdino_common::AppConfig,
    rushdino_common::FakeProbeConfig,
    std::path::PathBuf,
    String,
) {
    let executable = write_probe_executable(home, &format!("recovery-{mode}"));
    let fake = fake_probe_config(home, &executable, mode, 5_000);
    let mut config = fixture::config(home);
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let barriers = home.join("barriers");
    if with_barriers {
        std::fs::create_dir_all(&barriers).unwrap();
        config
            .orchestration
            .pilot
            .as_mut()
            .unwrap()
            .test_barrier_dir = Some(barriers.clone());
    }
    let server = ProbeServer::start(home, config.clone(), SECRET).await;
    let command = envelope();
    let (status, admitted) = server
        .request("POST", "/api/orchestration/works", command.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{admitted}");
    let work_id = command["workId"].as_str().unwrap().to_owned();
    (server, config, fake, barriers, work_id)
}

async fn wait_file(path: &std::path::Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_server_exit(server: &mut ProbeServer) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "server did not crash at failpoint"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for_revision(server: &ProbeServer, work_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, work) = server
            .request("GET", &work_path(work_id), Value::Null, SECRET)
            .await;
        assert_eq!(status, 200, "{work}");
        if work["revisionId"].is_string() {
            return work;
        }
        assert!(
            Instant::now() < deadline,
            "startup did not dispatch planning: {work}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn snapshot(server: &ProbeServer, work_id: &str) -> Value {
    let (status, work) = server
        .request("GET", &work_path(work_id), Value::Null, SECRET)
        .await;
    assert_eq!(status, 200, "{work}");
    work
}

async fn events(server: &ProbeServer, work_id: &str) -> Vec<Value> {
    let (status, page) = server
        .request(
            "GET",
            &format!("{}/events?after=0&limit=200", work_path(work_id)),
            Value::Null,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{page}");
    page["items"].as_array().unwrap().clone()
}

fn reconcile_command(work: &Value) -> Value {
    json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile",
        "expectedWorkVersion": work["workVersion"],
        "expectedRevisionId": work["revisionId"],
        "payload": {},
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveProcessIdentity {
    pid: u32,
    invocation_token: String,
    start_marker: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveUsage {
    tokens: Option<u64>,
    cost_usd: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
enum ArchivedPlanningVerdict {
    Valid {
        plan: PlanV1,
        digest: String,
        usage: ArchiveUsage,
        effective_model: Option<String>,
        validated_remaining_seconds: u64,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ArchivePayload {
    Planning {
        verdict: ArchivedPlanningVerdict,
        timeout_ms: u64,
    },
}

#[derive(Serialize)]
struct ArchiveDigestContent<'a> {
    schema_version: u32,
    archive_id: &'a str,
    kind: &'a str,
    invocation_id: &'a str,
    owner_id: &'a str,
    work_id: &'a str,
    archived_at: &'a str,
    process_identity: &'a Option<ArchiveProcessIdentity>,
    result: &'a Value,
    payload: &'a ArchivePayload,
}

fn archive_payload_digest(archive: &Value) -> String {
    use sha2::Digest as _;
    let process_identity: Option<ArchiveProcessIdentity> =
        serde_json::from_value(archive["processIdentity"].clone()).unwrap();
    let payload: ArchivePayload = serde_json::from_value(archive["payload"].clone()).unwrap();
    let content = ArchiveDigestContent {
        schema_version: archive["schemaVersion"].as_u64().unwrap() as u32,
        archive_id: archive["archiveId"].as_str().unwrap(),
        kind: archive["kind"].as_str().unwrap(),
        invocation_id: archive["invocationId"].as_str().unwrap(),
        owner_id: archive["ownerId"].as_str().unwrap(),
        work_id: archive["workId"].as_str().unwrap(),
        archived_at: archive["archivedAt"].as_str().unwrap(),
        process_identity: &process_identity,
        result: &archive["result"],
        payload: &payload,
    };
    let bytes = serde_json::to_vec(&content).unwrap();
    let digest = sha2::Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn rehash_archive(archive: &mut Value) {
    archive["payloadDigest"] = json!(archive_payload_digest(archive));
}

struct OrphanPlanningArchive {
    home: tempfile::TempDir,
    config: rushdino_common::AppConfig,
    fake: rushdino_common::FakeProbeConfig,
    work_id: String,
    archive_path: PathBuf,
    archive: Value,
}

async fn create_orphan_planning_archive() -> OrphanPlanningArchive {
    let home = tempfile::tempdir().unwrap();
    let (mut server, config, fake, barriers, work_id) = setup(home.path(), "ready", true).await;
    qualify(&server, &work_id).await;

    // Keep the request response deterministic, then crash after its real planner result
    // has been durably published to disk but before the database registers that result.
    let before = snapshot(&server, &work_id).await;
    let resume = resume_command(
        before["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let before_launch_hold = barriers.join("planning-before-launch.hold");
    let before_launch_reached = barriers.join("planning-before-launch.reached");
    let archive_reached = barriers.join("result-archive-before-registration.reached");
    let crash = barriers.join("crash-after-result-archive");
    std::fs::write(&before_launch_hold, "hold").unwrap();
    std::fs::write(&crash, "crash").unwrap();
    let (status, accepted) = server
        .request(
            "POST",
            &format!("{}/commands", work_path(&work_id)),
            resume,
            SECRET,
        )
        .await;
    assert_eq!(status, 202, "{accepted}");
    wait_file(&before_launch_reached, Duration::from_secs(10)).await;
    std::fs::remove_file(&before_launch_hold).unwrap();
    wait_file(&archive_reached, Duration::from_secs(10)).await;
    wait_server_exit(&mut server).await;
    drop(server);

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let root = home.path().join("pilot-result-archives");
    let mut planning_files = std::fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| {
            let value = serde_json::from_slice::<Value>(&std::fs::read(&path).ok()?).ok()?;
            (value["kind"] == "planning" && value["workId"] == work_id).then_some((path, value))
        })
        .collect::<Vec<_>>();
    assert_eq!(planning_files.len(), 1, "one planning archive for the Work");
    let (archive_path, archive) = planning_files.pop().unwrap();
    let invocation_id = archive["invocationId"].as_str().unwrap();
    assert_eq!(
        archive_path.file_name().unwrap().to_string_lossy(),
        format!("{}.json", sha256_hex(invocation_id.as_bytes())),
        "archive key is derived from the invocation identity"
    );
    assert_eq!(archive["payloadDigest"].as_str().unwrap().len(), 64);
    assert_eq!(archive["payloadDigest"], archive_payload_digest(&archive));
    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 0, "the failpoint is before database registration");
    pool.close().await;

    OrphanPlanningArchive {
        home,
        config,
        fake,
        work_id,
        archive_path,
        archive,
    }
}

async fn registered_archive_count(home: &std::path::Path, invocation_id: &str) -> i64 {
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    count
}

async fn assert_archive_not_registered(orphan: &OrphanPlanningArchive) {
    let invocation_id = orphan.archive["invocationId"].as_str().unwrap();
    assert_eq!(
        registered_archive_count(orphan.home.path(), invocation_id).await,
        0
    );
    let server = ProbeServer::start(orphan.home.path(), orphan.config.clone(), SECRET).await;
    let work = snapshot(&server, &orphan.work_id).await;
    assert_eq!(work["state"], "unknown", "{work}");
    assert_eq!(work["reason"], "invocation_unresolved");
    assert!(
        work["revisionId"].is_null(),
        "invalid evidence cannot admit a plan"
    );
    assert_eq!(
        planner_launch_count(&orphan.fake),
        1,
        "no redispatch without valid evidence"
    );
    drop(server);
}

#[tokio::test]
async fn immutable_orphan_planner_archive_registers_the_exact_result_once() {
    let _serial = SERIAL.lock().await;
    let orphan = create_orphan_planning_archive().await;
    let original_bytes = std::fs::read(&orphan.archive_path).unwrap();
    let invocation_id = orphan.archive["invocationId"].as_str().unwrap();
    assert_eq!(orphan.archive["result"]["code"], "plan_valid");
    assert_eq!(orphan.archive["payload"]["kind"], "planning");
    assert_eq!(orphan.archive["payload"]["verdict"]["verdict"], "valid");

    let restarted = ProbeServer::start(orphan.home.path(), orphan.config.clone(), SECRET).await;
    let work = snapshot(&restarted, &orphan.work_id).await;
    let revision_id = work["revisionId"].as_str().unwrap().to_owned();
    assert!(revision_id.starts_with("rev_"), "{work}");
    assert_eq!(work["planning"]["attempts"][0]["state"], "plan_admitted");
    assert_eq!(work["planning"]["attempts"][0]["launchState"], "completed");
    assert_eq!(
        planner_launch_count(&orphan.fake),
        1,
        "recovery registers, never relaunches"
    );

    let (status, plan) = restarted
        .request(
            "GET",
            &format!("{}/plan", work_path(&orphan.work_id)),
            Value::Null,
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{plan}");
    assert_eq!(plan["revision"]["revisionId"], work["revisionId"]);

    let pool = rushdino_common::db::init_pool(&orphan.home.path().join("data.db"))
        .await
        .unwrap();
    let (archive_id, kind, owner_id, work_id, payload_digest): (
        String,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT archive_id,kind,owner_id,work_id,payload_digest FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(archive_id, orphan.archive["archiveId"]);
    assert_eq!(kind, "planning");
    assert_eq!(work_id, orphan.work_id);
    assert_eq!(payload_digest, orphan.archive["payloadDigest"]);
    let expected_owner: String =
        sqlx::query_scalar("SELECT owner_id FROM orchestration_works WHERE work_id=?")
            .bind(&orphan.work_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(owner_id, expected_owner);
    let (invocation_state, result_json): (String, Option<String>) = sqlx::query_as(
        "SELECT state,result_json FROM orchestration_invocations WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(invocation_state, "completed");
    assert_eq!(
        serde_json::from_str::<Value>(&result_json.unwrap()).unwrap(),
        orphan.archive["result"]
    );
    let archive_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(archive_rows, 1);
    pool.close().await;
    assert_eq!(std::fs::read(&orphan.archive_path).unwrap(), original_bytes);

    let mut conflicting_archive = orphan.archive.clone();
    conflicting_archive["archiveId"] = json!(uuid::Uuid::new_v4().to_string());
    rehash_archive(&mut conflicting_archive);
    assert_ne!(
        conflicting_archive["payloadDigest"], orphan.archive["payloadDigest"],
        "changing the immutable archive identity changes its digest"
    );
    std::fs::write(
        &orphan.archive_path,
        serde_json::to_vec(&conflicting_archive).unwrap(),
    )
    .unwrap();
    drop(restarted);

    let again = ProbeServer::start(orphan.home.path(), orphan.config, SECRET).await;
    assert_eq!(
        snapshot(&again, &orphan.work_id).await["revisionId"],
        revision_id
    );
    assert_eq!(planner_launch_count(&orphan.fake), 1);
    assert!(
        !orphan.archive_path.exists(),
        "conflicting registration is quarantined"
    );
    let quarantine = orphan.home.path().join("pilot-result-archives/quarantine");
    let files = std::fs::read_dir(&quarantine)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].contains("-conflict-"), "{files:?}");
    let pool = rushdino_common::db::init_pool(&orphan.home.path().join("data.db"))
        .await
        .unwrap();
    let (registered_id, registered_digest): (String, String) = sqlx::query_as(
        "SELECT archive_id,payload_digest FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(registered_id, orphan.archive["archiveId"]);
    assert_eq!(registered_digest, orphan.archive["payloadDigest"]);
    let registered_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_result_archives WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        registered_count, 1,
        "the original immutable registration remains"
    );
    let (state, result_json): (String, Option<String>) = sqlx::query_as(
        "SELECT state,result_json FROM orchestration_invocations WHERE invocation_id=?",
    )
    .bind(invocation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, "completed");
    assert_eq!(
        serde_json::from_str::<Value>(&result_json.unwrap()).unwrap(),
        orphan.archive["result"]
    );
    pool.close().await;
    assert_eq!(planner_launch_count(&orphan.fake), 1);
}

#[tokio::test]
async fn corrupt_orphan_archive_is_quarantined_and_cannot_admit_its_plan() {
    let _serial = SERIAL.lock().await;
    let orphan = create_orphan_planning_archive().await;
    let mut corrupt = orphan.archive.clone();
    let original_digest = corrupt["payloadDigest"].as_str().unwrap();
    let corrupt_digest = "0".repeat(64);
    assert_ne!(original_digest, corrupt_digest);
    corrupt["payloadDigest"] = json!(corrupt_digest);
    std::fs::write(&orphan.archive_path, serde_json::to_vec(&corrupt).unwrap()).unwrap();

    assert_archive_not_registered(&orphan).await;
    assert!(
        !orphan.archive_path.exists(),
        "invalid archive leaves the active root"
    );
    let quarantine = orphan.home.path().join("pilot-result-archives/quarantine");
    let files = std::fs::read_dir(&quarantine)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].contains("-invalid-"), "{files:?}");
}

#[tokio::test]
async fn missing_orphan_archive_keeps_the_interrupted_invocation_unknown() {
    let _serial = SERIAL.lock().await;
    let orphan = create_orphan_planning_archive().await;
    std::fs::remove_file(&orphan.archive_path).unwrap();

    assert_archive_not_registered(&orphan).await;
    assert!(!orphan.archive_path.exists());
}

#[tokio::test]
async fn archive_with_conflicting_filesystem_identity_is_rejected() {
    let _serial = SERIAL.lock().await;
    let orphan = create_orphan_planning_archive().await;
    // A well-formed, self-consistent envelope at this attempt's key must still
    // carry this attempt's identity; its digest alone is insufficient.
    let mut conflict = orphan.archive.clone();
    conflict["invocationId"] = json!(uuid::Uuid::new_v4().to_string());
    rehash_archive(&mut conflict);
    std::fs::write(&orphan.archive_path, serde_json::to_vec(&conflict).unwrap()).unwrap();
    assert_archive_not_registered(&orphan).await;
    assert!(
        !orphan.archive_path.exists(),
        "mis-keyed evidence is quarantined"
    );
    let quarantine = orphan.home.path().join("pilot-result-archives/quarantine");
    assert_eq!(std::fs::read_dir(quarantine).unwrap().count(), 1);
}

#[tokio::test]
async fn crash_after_resume_receipt_recovers_once_and_replays_across_restart() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let (mut server, config, fake, barriers, work_id) = setup(home.path(), "ready", true).await;
    qualify(&server, &work_id).await;

    let path = work_path(&work_id);
    let before = snapshot(&server, &work_id).await;
    let resume = resume_command(
        before["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let failpoint = barriers.join("crash-after-resume-commit");
    std::fs::write(&failpoint, "crash").unwrap();
    let status = server
        .try_request("POST", &format!("{path}/commands"), resume.clone(), SECRET)
        .await;
    assert_eq!(status, None, "failpoint should sever the committed request");
    wait_server_exit(&mut server).await;
    assert_eq!(
        planner_launch_count(&fake),
        0,
        "commit crash precedes dispatch"
    );
    std::fs::remove_file(failpoint).unwrap();
    drop(server);

    let restarted = ProbeServer::start(home.path(), config.clone(), SECRET).await;
    let (status, replay) = restarted
        .request("POST", &format!("{path}/commands"), resume.clone(), SECRET)
        .await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(replay["receipt"]["operation"], "resume");

    let planned = wait_for_revision(&restarted, &work_id).await;
    assert_eq!(planned["planning"]["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(
        planner_launch_count(&fake),
        1,
        "committed resume launches once"
    );
    let settled_events = events(&restarted, &work_id).await;
    let _ = snapshot(&restarted, &work_id).await;
    assert_eq!(events(&restarted, &work_id).await, settled_events);

    drop(restarted);
    let again = ProbeServer::start(home.path(), config, SECRET).await;
    let (status, replay_after_restart) = again
        .request("POST", &format!("{path}/commands"), resume, SECRET)
        .await;
    assert_eq!(status, 200, "{replay_after_restart}");
    assert_eq!(
        replay_after_restart["receipt"], replay["receipt"],
        "the original durable receipt survives restart"
    );
    assert_eq!(
        snapshot(&again, &work_id).await["revisionId"],
        planned["revisionId"]
    );
    assert_eq!(events(&again, &work_id).await, settled_events);
    assert_eq!(
        planner_launch_count(&fake),
        1,
        "replay/read/restart do not relaunch"
    );
}

#[tokio::test]
async fn unresolved_intent_holds_global_slot_and_reconcile_is_evidence_only_and_idempotent() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let (server, config, fake, barriers, first_id) = setup(home.path(), "ready", true).await;
    qualify(&server, &first_id).await;

    // Qualify a second Work while the exclusive process slot is free. Its later resume
    // can then test the unresolved intent boundary without launching another probe.
    let second = envelope();
    let (status, admitted) = server
        .request("POST", "/api/orchestration/works", second.clone(), SECRET)
        .await;
    assert_eq!(status, 202, "{admitted}");
    let second_id = second["workId"].as_str().unwrap().to_owned();
    qualify(&server, &second_id).await;

    let first_path = work_path(&first_id);
    let first_before = snapshot(&server, &first_id).await;
    let resume = resume_command(
        first_before["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let hold = barriers.join("planning-before-launch.hold");
    let reached = barriers.join("planning-before-launch.reached");
    std::fs::write(&hold, "hold before spawn").unwrap();
    let (status, accepted) = server
        .request("POST", &format!("{first_path}/commands"), resume, SECRET)
        .await;
    assert_eq!(status, 202, "{accepted}");
    wait_file(&reached, Duration::from_secs(10)).await;
    assert_eq!(
        planner_launch_count(&fake),
        0,
        "first intent has not spawned"
    );
    drop(server);
    std::fs::remove_file(&hold).unwrap();
    std::fs::remove_file(&reached).unwrap();

    let restarted = ProbeServer::start(home.path(), config.clone(), SECRET).await;
    let unknown = snapshot(&restarted, &first_id).await;
    assert_eq!(unknown["state"], "unknown", "{unknown}");
    assert_eq!(unknown["reason"], "invocation_unresolved");
    assert_eq!(
        unknown["planning"]["attempts"][0]["outcomeCode"],
        "unknown_after_restart"
    );

    let second_path = work_path(&second_id);
    let second_before = snapshot(&restarted, &second_id).await;
    let probe_launches_before = probe_launch_count(&fake);
    let second_resume = resume_command(
        second_before["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, blocked) = restarted
        .request(
            "POST",
            &format!("{second_path}/commands"),
            second_resume,
            SECRET,
        )
        .await;
    assert_eq!(status, 409, "{blocked}");
    assert_eq!(blocked["error"], "connection_not_ready", "{blocked}");
    assert_eq!(
        snapshot(&restarted, &second_id).await["state"],
        second_before["state"]
    );
    assert_eq!(
        planner_launch_count(&fake),
        0,
        "unknown intent keeps the global slot"
    );
    let (_, connection_report) = restarted
        .request(
            "GET",
            &connections_path(&second_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    let blocked_probe = probe_command(
        Some(&second_id),
        second_before["workVersion"].as_u64().unwrap(),
        connection_item(&connection_report, "fake")["contextFingerprint"]
            .as_str()
            .unwrap(),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, blocked_probe) = restarted
        .request("POST", &probe_path("fake"), blocked_probe, SECRET)
        .await;
    assert_eq!(status, 409, "{blocked_probe}");
    assert_eq!(
        blocked_probe["error"], "invocation_unresolved",
        "{blocked_probe}"
    );
    assert_eq!(probe_launch_count(&fake), probe_launches_before);

    let first_events = events(&restarted, &first_id).await;
    assert!(
        first_events
            .iter()
            .any(|event| { event["type"] == "interrupted_process_observed" }),
        "startup records its evidence observation before reconciliation: {first_events:?}"
    );
    let untouched_reconcile = reconcile_command(&unknown);
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            untouched_reconcile,
            "wrong-fixture-secret",
        )
        .await;
    assert_eq!(
        status, 401,
        "reconcile requires the configured signature: {rejected}"
    );
    let (status, rejected) = restarted
        .request("GET", &first_path, Value::Null, "wrong-fixture-secret")
        .await;
    assert_eq!(
        status, 401,
        "Work reads require the configured signature: {rejected}"
    );
    let (status, rejected) = restarted
        .request(
            "GET",
            &format!("{first_path}/events?after=0&limit=200"),
            Value::Null,
            "wrong-fixture-secret",
        )
        .await;
    assert_eq!(
        status, 401,
        "event reads require the configured signature: {rejected}"
    );
    assert_eq!(events(&restarted, &first_id).await, first_events);
    let invalid_assertion = json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile",
        "expectedWorkVersion": unknown["workVersion"],
        "expectedRevisionId": null,
        "forceSuccess": true,
        "payload": {},
    });
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            invalid_assertion,
            SECRET,
        )
        .await;
    assert_eq!(
        status, 422,
        "operator-supplied success is not accepted: {rejected}"
    );
    let invalid_no_effects = json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile",
        "expectedWorkVersion": unknown["workVersion"],
        "expectedRevisionId": null,
        "payload": {"noEffects": true},
    });
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            invalid_no_effects,
            SECRET,
        )
        .await;
    assert_eq!(
        status, 422,
        "operator-supplied no-effects proof is not accepted: {rejected}"
    );
    assert_eq!(snapshot(&restarted, &first_id).await["state"], "unknown");
    assert_eq!(events(&restarted, &first_id).await, first_events);

    let stale_version = json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile",
        "expectedWorkVersion": unknown["workVersion"].as_u64().unwrap() + 1,
        "expectedRevisionId": null,
        "payload": {},
    });
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            stale_version,
            SECRET,
        )
        .await;
    assert_eq!(
        status, 409,
        "stale reconcile version is rejected: {rejected}"
    );
    assert_eq!(rejected["error"], "stale_work_version", "{rejected}");
    assert_eq!(events(&restarted, &first_id).await, first_events);

    let reconcile = reconcile_command(&unknown);
    let (status, scheduled) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            reconcile.clone(),
            SECRET,
        )
        .await;
    assert_eq!(status, 202, "{scheduled}");
    assert_eq!(scheduled["reconciliation"], "scheduled");
    assert_eq!(scheduled["receipt"]["operation"], "reconcile");
    assert_eq!(snapshot(&restarted, &first_id).await["state"], "unknown");
    let after_schedule = events(&restarted, &first_id).await;
    assert_eq!(after_schedule.len(), first_events.len() + 1);
    assert_eq!(
        after_schedule.last().unwrap()["type"],
        "reconciliation_requested"
    );

    let (status, replay) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            reconcile.clone(),
            SECRET,
        )
        .await;
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["receipt"], scheduled["receipt"]);
    assert_eq!(events(&restarted, &first_id).await, after_schedule);
    let mut content_mismatch = reconcile.clone();
    content_mismatch["expectedWorkVersion"] = json!(unknown["workVersion"].as_u64().unwrap() + 1);
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            content_mismatch,
            SECRET,
        )
        .await;
    assert_eq!(
        status, 409,
        "command ID cannot change its content: {rejected}"
    );
    assert_eq!(rejected["error"], "command_content_conflict", "{rejected}");
    let stale_new_command = json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "reconcile",
        "expectedWorkVersion": unknown["workVersion"],
        "expectedRevisionId": null,
        "payload": {},
    });
    let (status, rejected) = restarted
        .request(
            "POST",
            &format!("{first_path}/commands"),
            stale_new_command,
            SECRET,
        )
        .await;
    assert_eq!(
        status, 409,
        "new reconciliation uses current version: {rejected}"
    );
    assert_eq!(rejected["error"], "stale_work_version", "{rejected}");
    assert_eq!(events(&restarted, &first_id).await, after_schedule);
    let state_after_reads = snapshot(&restarted, &first_id).await;
    assert_eq!(state_after_reads["state"], "unknown");
    assert_eq!(events(&restarted, &first_id).await, after_schedule);

    drop(restarted);
    let again = ProbeServer::start(home.path(), config, SECRET).await;
    let (status, replay_after_restart) = again
        .request("POST", &format!("{first_path}/commands"), reconcile, SECRET)
        .await;
    assert_eq!(status, 200, "{replay_after_restart}");
    assert_eq!(replay_after_restart["receipt"], scheduled["receipt"]);
    assert_eq!(events(&again, &first_id).await, after_schedule);
    assert_eq!(snapshot(&again, &first_id).await["state"], "unknown");
    assert_eq!(planner_launch_count(&fake), 0);
}

#[tokio::test]
async fn restored_probe_archive_resolves_unknown_in_background_without_relaunch() {
    let _serial = SERIAL.lock().await;
    let home = tempfile::tempdir().unwrap();
    let (mut server, config, fake, barriers, work_id) = setup(home.path(), "ready", true).await;
    let before = snapshot(&server, &work_id).await;
    let (_, report) = server
        .request(
            "GET",
            &connections_path(&work_id, ProbeTask::Planner),
            Value::Null,
            SECRET,
        )
        .await;
    let command = probe_command(
        Some(&work_id),
        before["workVersion"].as_u64().unwrap(),
        connection_item(&report, "fake")["contextFingerprint"]
            .as_str()
            .unwrap(),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let hold = barriers.join("result-archive-before-registration.hold");
    let crash = barriers.join("crash-after-result-archive");
    std::fs::write(&hold, "hold").unwrap();
    std::fs::write(&crash, "crash").unwrap();
    let (status, receipt) = server
        .request("POST", &probe_path("fake"), command, SECRET)
        .await;
    assert_eq!(status, 202, "{receipt}");
    let id = receipt["invocationId"].as_str().unwrap();
    wait_file(
        &barriers.join("result-archive-before-registration.reached"),
        Duration::from_secs(10),
    )
    .await;
    std::fs::remove_file(&hold).unwrap();
    wait_server_exit(&mut server).await;
    drop(server);
    std::fs::remove_file(crash).unwrap();
    let path = home
        .path()
        .join("pilot-result-archives")
        .join(format!("{}.json", sha256_hex(id.as_bytes())));
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let restarted = ProbeServer::start(home.path(), config, SECRET).await;
    let unknown = snapshot(&restarted, &work_id).await;
    assert_eq!(unknown["state"], "unknown");
    assert_eq!(registered_archive_count(home.path(), id).await, 0);
    std::fs::write(&path, &bytes).unwrap();
    // No reconcile/maintenance command: the durable unresolved entry drives recovery.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let recovered = snapshot(&restarted, &work_id).await;
        if recovered["state"] == "waiting_for_connection" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "late archive did not resolve Work: {recovered}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert_eq!(registered_archive_count(home.path(), id).await, 1);
    assert_eq!(probe_launch_count(&fake), 1);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
