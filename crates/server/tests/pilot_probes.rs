#[path = "support/pilot_work.rs"]
mod fixture;
#[path = "support/pilot_planning.rs"]
mod planning;
#[path = "support/pilot_probes.rs"]
mod probes;
mod support;

use axum::http::StatusCode;
use fixture::*;
use probes::*;
use rushdino_common::orchestration::{ProbeClass, ProbeTask};
use serde_json::{json, Value};
use sqlx::Row;

#[tokio::test]
async fn six_observed_probe_classes_qualify_only_the_requested_task_and_resume_replays() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-ready");
    let fake = fake_probe_config(home.path(), &executable, "ready", 5_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let initial_work = work_path(work_id);
    let (status, before) = request(app.clone(), "GET", &initial_work, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(before["state"], "waiting_for_connection");
    assert_eq!(before["budget"]["attemptsConsumed"], 0);
    let deadline = before["deadline"].clone();

    let (status, initial_report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{initial_report}");
    let initial = connection_item(&initial_report, "fake");
    assert_eq!(initial["readiness"], "unknown");
    assert!(initial["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["code"] == "evidence_missing"));

    let mut last_command = Value::Null;
    let mut last_receipt = Value::Null;
    for (index, class) in PROBE_CLASSES.into_iter().enumerate() {
        let (command, accepted, observed) = submit_work_probe(
            app.clone(),
            work_id,
            "fake",
            ProbeTask::Planner,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        )
        .await;
        assert_eq!(observed["state"], "completed", "{observed}");
        assert_eq!(observed["result"]["code"], "probe_supported", "{observed}");
        let response = &observed["result"]["reply"];
        assert_eq!(response["protocolVersion"], 1);
        assert_eq!(
            response["actualTokens"],
            u64::from(class == ProbeClass::Inference)
        );
        assert_eq!(response["actualCostUsd"].as_f64(), Some(0.0));
        if class == ProbeClass::Inference {
            assert_eq!(response["effectiveModel"], "fixture-model");
        }

        let (status, snapshot) = request(app.clone(), "GET", &initial_work, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        assert_eq!(snapshot["deadline"], deadline);
        assert_eq!(snapshot["budget"]["attemptsConsumed"], index + 1);
        assert_eq!(snapshot["budget"]["tokensUsedKnown"], u64::from(index >= 3));
        assert_eq!(snapshot["budget"]["tokensReserved"], 0);
        assert_eq!(snapshot["budget"]["activeProcesses"], 0);
        last_command = command;
        last_receipt = accepted["receipt"].clone();
    }

    let (status, report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let ready = connection_item(&report, "fake");
    assert_eq!(ready["readiness"], "ready", "{ready}");
    assert_eq!(ready["reasons"], json!([]));
    assert_eq!(ready["qualifiedEvidenceIds"].as_array().unwrap().len(), 6);
    assert_eq!(ready["dimensions"].as_array().unwrap().len(), 6);
    assert!(ready["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|d| d["observed"] == true && d["declared"] == false));
    assert_eq!(ready["effectiveModel"], "fixture-model");

    let (status, code_report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Code),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{code_report}");
    let code = connection_item(&code_report, "fake");
    assert_eq!(
        code["readiness"], "unknown",
        "planner evidence cannot qualify code"
    );
    assert!(code["qualifiedEvidenceIds"].as_array().unwrap().is_empty());
    assert!(code["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["code"] == "evidence_missing"));

    let replay_path = format!(
        "{initial_work}/commands/{}",
        last_command["commandId"].as_str().unwrap()
    );
    let (status, replay) = request(
        app.clone(),
        "POST",
        &probe_path("fake"),
        last_command.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["receipt"], last_receipt);
    let (status, stored_probe_receipt) =
        request(app.clone(), "GET", &replay_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{stored_probe_receipt}");
    assert_eq!(stored_probe_receipt["receipt"], last_receipt);
    assert_eq!(
        launch_count(&fake),
        6,
        "a receipt replay must not invoke the executable again"
    );

    let (status, before_resume) = request(app.clone(), "GET", &initial_work, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{before_resume}");
    let resume = resume_command(
        before_resume["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, queued) = request(
        app.clone(),
        "POST",
        &format!("{initial_work}/commands"),
        resume.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["receipt"]["operation"], "resume");
    let resume_receipt = queued["receipt"].clone();
    let (status, stored_resume_receipt) = request(
        app.clone(),
        "GET",
        &format!(
            "{initial_work}/commands/{}",
            resume["commandId"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored_resume_receipt}");
    assert_eq!(stored_resume_receipt["receipt"], resume_receipt);

    // Resume schedules exactly one planner launch from durable state; wait for it to settle.
    let resumed_work = planning::wait_for_planning(app.clone(), work_id).await;
    assert_eq!(resumed_work["state"], "waiting_for_connection");
    assert_eq!(resumed_work["reason"], "code_connection_not_ready");
    assert_eq!(resumed_work["deadline"], deadline);
    let budget_after_resume = resumed_work["budget"].clone();
    let (status, resume_replay) = request(
        app.clone(),
        "POST",
        &format!("{initial_work}/commands"),
        resume,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resume_replay}");
    assert_eq!(resume_replay["replayed"], true);
    assert_eq!(resume_replay["receipt"], resume_receipt);
    let (status, after_replay) = request(app, "GET", &initial_work, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{after_replay}");
    assert_eq!(after_replay["deadline"], deadline);
    assert_eq!(after_replay["budget"], budget_after_resume);
    assert_eq!(probe_launch_count(&fake), 6);
    assert_eq!(
        planner_launch_count(&fake),
        1,
        "resume replay must not launch the planner again"
    );
}

#[tokio::test]
async fn unknown_inference_cost_with_a_hard_cap_keeps_qualified_evidence_blocked() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-unknown-cost");
    let fake = fake_probe_config(home.path(), &executable, "unknown-cost", 5_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake);
    set_budget_limits(&mut config, 30, 100, 300);
    set_hard_cost_cap(&mut config, 5.0);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let mut inference = Value::Null;
    // The unknown-cost observation is last: it must prevent any further admission.
    for class in [
        ProbeClass::Metadata,
        ProbeClass::Protocol,
        ProbeClass::Auth,
        ProbeClass::Tool,
        ProbeClass::Lifecycle,
        ProbeClass::Inference,
    ] {
        let (command, _, observed) = submit_work_probe(
            app.clone(),
            work_id,
            "fake",
            ProbeTask::Planner,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        )
        .await;
        assert_eq!(observed["state"], "completed", "{observed}");
        assert_eq!(observed["result"]["reply"]["outcome"], "supported");
        if class == ProbeClass::Inference {
            assert!(observed["result"]["reply"]["actualCostUsd"].is_null());
            inference = command;
        }
    }

    let path = work_path(work_id);
    let (status, snapshot) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    assert_eq!(snapshot["budget"]["attemptsConsumed"], 6);
    assert_eq!(snapshot["budget"]["costUnknown"], true);
    assert_eq!(snapshot["budget"]["limits"]["max_cost_usd"], 5.0);

    let (status, report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let item = connection_item(&report, "fake");
    assert_eq!(item["readiness"], "blocked");
    assert_eq!(item["qualifiedEvidenceIds"].as_array().unwrap().len(), 6);
    assert!(item["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason["code"] == "cost_usage_unknown"));
    assert_eq!(item["effectiveModel"], "fixture-model");

    let resume = resume_command(
        snapshot["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, blocked) = request(app, "POST", &format!("{path}/commands"), resume).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"], "connection_not_ready");
    assert_eq!(inference["requestedModel"], "fixture-model");
}

#[tokio::test]
async fn deep_config_file_change_with_same_length_and_restored_mtime_invalidates_evidence() {
    use std::io::Write;

    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-config-context");
    let fake = fake_probe_config(home.path(), &executable, "config-context", 5_000);
    let nested_file = fake.config_dir.join("one/two/three/four/five/settings.dat");
    std::fs::create_dir_all(nested_file.parent().unwrap()).unwrap();
    std::fs::write(&nested_file, b"aaaa").unwrap();
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake);
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let (_, _, observed) = submit_work_probe(
        app.clone(),
        work_id,
        "fake",
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    )
    .await;
    assert_eq!(observed["state"], "completed");

    let previous_mtime = std::fs::metadata(&nested_file).unwrap().modified().unwrap();
    let mut same_length_replacement = std::fs::OpenOptions::new()
        .write(true)
        .open(&nested_file)
        .unwrap();
    same_length_replacement.write_all(b"bbbb").unwrap();
    same_length_replacement
        .set_modified(previous_mtime)
        .unwrap();
    drop(same_length_replacement);
    let metadata_after = std::fs::metadata(&nested_file).unwrap();
    assert_eq!(metadata_after.len(), 4);
    assert_eq!(metadata_after.modified().unwrap(), previous_mtime);

    let (status, report) = request(
        app,
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let item = connection_item(&report, "fake");
    assert_eq!(item["readiness"], "unknown");
    assert!(item["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason["code"] == "evidence_stale"));
    assert_eq!(item["evidence"].as_array().unwrap().len(), 1);
    assert_eq!(item["qualifiedEvidenceIds"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn public_readiness_orders_all_states_and_keeps_failure_output_sanitized() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-classifier");
    let mut config = fixture::config(home.path());
    let ready = fake_probe_config(home.path(), &executable, "ready", 5_000);
    let auth = fake_probe_config(home.path(), &executable, "auth", 5_000);
    let denied = fake_probe_config(home.path(), &executable, "denied", 5_000);
    let malformed = fake_probe_config(home.path(), &executable, "malformed", 5_000);
    setup_fake_profile(&mut config, "fake", ready.clone());
    setup_fake_profile(&mut config, "auth", auth.clone());
    setup_fake_profile(&mut config, "denied", denied.clone());
    setup_fake_profile(&mut config, "malformed", malformed.clone());
    add_unconfigured_fake(&mut config, "missing");
    add_installed_unsupported_cli(&mut config, home.path());
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let work_path = work_path(work_id);

    let (status, before) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(connection_item(&before, "missing")["readiness"], "missing");
    assert_eq!(
        connection_item(&before, "native")["readiness"],
        "unsupported"
    );
    assert_eq!(connection_item(&before, "native")["installed"], true);
    assert!(connection_item(&before, "native")["qualifiedEvidenceIds"]
        .as_array()
        .unwrap()
        .is_empty());
    let missing_codes = connection_item(&before, "missing")["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason["code"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(missing_codes.contains(&"installation_missing"));
    assert!(missing_codes.contains(&"adapter_unqualified"));
    assert!(missing_codes.contains(&"evidence_missing"));

    let (_, initial_work) = request(app.clone(), "GET", &work_path, Value::Null).await;
    let fake_fingerprint = connection_item(&before, "fake")["contextFingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    let forged_actor = {
        let mut command = probe_command(
            Some(work_id),
            initial_work["workVersion"].as_u64().unwrap(),
            &fake_fingerprint,
            ProbeTask::Planner,
            ProbeClass::Metadata,
            None,
        );
        command["actor"] = json!("attacker-selected-operator");
        command
    };
    let actor_bytes = serde_json::to_vec(&forged_actor).unwrap();
    let (status, actor_error) = raw(
        app.clone(),
        "POST",
        &probe_path("fake"),
        actor_bytes.clone(),
        SECRET,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{actor_error}");
    assert_eq!(actor_error["error"], "invalid_probe_envelope");
    let (status, auth_error) = raw(
        app.clone(),
        "POST",
        &probe_path("fake"),
        actor_bytes,
        "invalid-fixture-credential",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{auth_error}");
    assert_eq!(
        launch_count(&ready),
        0,
        "unauthenticated or forged-actor requests must not launch"
    );

    let wrong_context = probe_command(
        Some(work_id),
        initial_work["workVersion"].as_u64().unwrap(),
        &"0".repeat(64),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, context_error) =
        request(app.clone(), "POST", &probe_path("fake"), wrong_context).await;
    assert_eq!(status, StatusCode::CONFLICT, "{context_error}");
    assert_eq!(context_error["error"], "connection_context_changed");
    assert_eq!(launch_count(&ready), 0);

    let (_, _, auth_observed) = submit_work_probe(
        app.clone(),
        work_id,
        "auth",
        ProbeTask::Planner,
        ProbeClass::Auth,
        None,
    )
    .await;
    assert_eq!(auth_observed["state"], "completed");
    let (_, _, denied_observed) = submit_work_probe(
        app.clone(),
        work_id,
        "denied",
        ProbeTask::Planner,
        ProbeClass::Tool,
        None,
    )
    .await;
    assert_eq!(denied_observed["state"], "completed");
    assert_eq!(denied_observed["result"]["reply"]["outcome"], "blocked");
    let (malformed_command, malformed_receipt, malformed_observed) = submit_work_probe(
        app.clone(),
        work_id,
        "malformed",
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    )
    .await;
    assert_eq!(malformed_observed["state"], "completed");
    assert_eq!(malformed_observed["result"]["code"], "invalid_probe_reply");
    assert!(malformed_observed["result"]["reply"].is_null());
    assert_eq!(launch_count(&malformed), 1);

    let (status, report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let states = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["connectionId"].as_str().unwrap(),
                item["readiness"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        vec![
            ("fake", "unknown"),
            ("auth", "auth_required"),
            ("denied", "blocked"),
            ("malformed", "unknown"),
            ("missing", "missing"),
            ("native", "unsupported"),
        ]
    );
    let auth_reasons = connection_item(&report, "auth")["reasons"]
        .as_array()
        .unwrap();
    assert!(auth_reasons
        .iter()
        .any(|reason| reason["code"] == "authentication_required"));
    assert!(auth_reasons
        .iter()
        .any(|reason| reason["code"] == "evidence_missing"));
    let denied_reasons = connection_item(&report, "denied")["reasons"]
        .as_array()
        .unwrap();
    assert!(denied_reasons
        .iter()
        .any(|reason| reason["code"] == "probe_denied"));
    assert!(denied_reasons
        .iter()
        .any(|reason| reason["code"] == "evidence_missing"));
    let malformed_reasons = connection_item(&report, "malformed")["reasons"]
        .as_array()
        .unwrap();
    assert!(malformed_reasons
        .iter()
        .any(|reason| reason["code"] == "probe_inconclusive"));
    assert!(malformed_reasons
        .iter()
        .any(|reason| reason["code"] == "evidence_missing"));

    let (status, work_snapshot) = request(app.clone(), "GET", &work_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{work_snapshot}");
    let (status, events) = request(
        app.clone(),
        "GET",
        &format!("{work_path}/events?after=0&limit=200"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{events}");
    let (status, receipt) = request(
        app.clone(),
        "GET",
        &format!(
            "{work_path}/commands/{}",
            malformed_command["commandId"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["receipt"], malformed_receipt["receipt"]);
    for public_output in [&report, &work_snapshot, &events, &receipt] {
        let encoded = public_output.to_string();
        assert!(
            !encoded.contains(STDOUT_SENTINEL),
            "stdout leaked through public output: {encoded}"
        );
        assert!(
            !encoded.contains(STDERR_SENTINEL),
            "stderr leaked through public output: {encoded}"
        );
    }

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let stored_results: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT result_json FROM orchestration_invocations WHERE work_id=? AND connection_id='malformed'",
    )
    .bind(work_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    let stored_events: Vec<String> =
        sqlx::query_scalar("SELECT payload_json FROM orchestration_events WHERE work_id=?")
            .bind(work_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    for persisted in stored_results.into_iter().flatten().chain(stored_events) {
        assert!(
            !persisted.contains(STDOUT_SENTINEL),
            "stdout leaked into persistence: {persisted}"
        );
        assert!(
            !persisted.contains(STDERR_SENTINEL),
            "stderr leaked into persistence: {persisted}"
        );
    }
}

#[tokio::test]
async fn timed_out_inference_remains_unknown_and_blocks_retry_and_resume_with_held_budget() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-slow");
    let slow = fake_probe_config(home.path(), &executable, "slow", 2_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", slow.clone());
    set_budget_limits(&mut config, 30, 100, 300);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let (status, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap();
    let (command, accepted, observed) = submit_work_probe(
        app.clone(),
        work_id,
        "fake",
        ProbeTask::Planner,
        ProbeClass::Inference,
        Some("fixture-model"),
    )
    .await;
    assert_eq!(accepted["receipt"]["operation"], "probe");
    assert_eq!(observed["state"], "unknown", "{observed}");
    assert_eq!(observed["result"]["code"], "execution_timeout");
    assert_eq!(observed["result"]["effectsKnown"], false);

    let path = work_path(work_id);
    let (status, unknown_work) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{unknown_work}");
    assert_eq!(unknown_work["state"], "unknown");
    assert_eq!(unknown_work["reason"], "invocation_unresolved");
    assert_eq!(unknown_work["budget"]["attemptsConsumed"], 1);
    assert_eq!(unknown_work["budget"]["tokensReserved"], 1);
    assert_eq!(unknown_work["budget"]["tokensUnknown"], true);
    assert_eq!(unknown_work["budget"]["activeProcesses"], 1);
    let deadline = unknown_work["deadline"].clone();

    let (status, unknown_report) = request(
        app.clone(),
        "GET",
        &connections_path(work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unknown_report}");
    let retry = probe_command(
        Some(work_id),
        unknown_work["workVersion"].as_u64().unwrap(),
        connection_item(&unknown_report, "fake")["contextFingerprint"]
            .as_str()
            .unwrap(),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, retry_error) = request(app.clone(), "POST", &probe_path("fake"), retry).await;
    assert_eq!(status, StatusCode::CONFLICT, "{retry_error}");
    assert_eq!(retry_error["error"], "work_not_waiting");

    let resume = resume_command(
        unknown_work["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    );
    let (status, resume_error) =
        request(app.clone(), "POST", &format!("{path}/commands"), resume).await;
    assert_eq!(status, StatusCode::CONFLICT, "{resume_error}");
    assert_eq!(resume_error["error"], "connection_not_ready");

    let (status, after) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["state"], "unknown");
    assert_eq!(after["deadline"], deadline);
    assert_eq!(after["budget"]["attemptsConsumed"], 1);
    assert_eq!(after["budget"]["tokensReserved"], 1);
    assert_eq!(
        launch_count(&slow),
        1,
        "unknown effects must prevent a second process launch"
    );
    let (status, original_receipt) = request(
        app,
        "GET",
        &format!("{path}/commands/{}", command["commandId"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{original_receipt}");
    assert_eq!(original_receipt["receipt"], accepted["receipt"]);
}

#[tokio::test]
async fn setup_probe_ledger_and_receipts_survive_new_context_and_larger_configured_budget() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-setup");
    let fake = fake_probe_config(home.path(), &executable, "setup-v1", 5_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 2, 100, 300);
    let app = support::build_test_app(home.path(), config.clone(), credentials(SECRET)).await;

    let path = "/api/orchestration/connections?task=planner";
    let (status, initial_report) = request(app.clone(), "GET", path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{initial_report}");
    let fingerprint_v1 = connection_item(&initial_report, "fake")["contextFingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        connection_item(&initial_report, "fake")["readiness"],
        "unknown"
    );

    let wrong_context = probe_command(
        None,
        0,
        &"0".repeat(64),
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, context_error) =
        request(app.clone(), "POST", &probe_path("fake"), wrong_context).await;
    assert_eq!(status, StatusCode::CONFLICT, "{context_error}");
    assert_eq!(context_error["error"], "connection_context_changed");
    assert_eq!(launch_count(&fake), 0);

    let command = probe_command(
        None,
        0,
        &fingerprint_v1,
        ProbeTask::Planner,
        ProbeClass::Metadata,
        None,
    );
    let (status, accepted) =
        request(app.clone(), "POST", &probe_path("fake"), command.clone()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let setup_work_id = accepted["workId"].as_str().unwrap().to_owned();
    let first_invocation = accepted["invocationId"].as_str().unwrap();
    let first_observed = wait_for_probe(
        app.clone(),
        &setup_work_id,
        "fake",
        ProbeTask::Planner,
        first_invocation,
    )
    .await;
    assert_eq!(first_observed["state"], "completed");
    let setup_path = work_path(&setup_work_id);
    let (status, first_work) = request(app.clone(), "GET", &setup_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{first_work}");
    assert_eq!(first_work["budget"]["attemptsConsumed"], 1);
    assert_eq!(first_work["budget"]["limits"]["max_attempts"], 2);
    assert_eq!(first_work["budget"]["tokensUsedKnown"], 0);
    let deadline = first_work["deadline"].clone();
    let (status, setup_report) = request(app.clone(), "GET", path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{setup_report}");
    let setup_view = &connection_item(&setup_report, "fake")["setupWork"];
    let mut setup_keys = setup_view
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    setup_keys.sort();
    assert_eq!(
        setup_keys,
        vec![
            "budget",
            "deadline",
            "reason",
            "state",
            "workId",
            "workVersion"
        ]
    );

    let (status, persisted_receipt) = request(
        app.clone(),
        "GET",
        &format!(
            "{setup_path}/commands/{}",
            command["commandId"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{persisted_receipt}");
    assert_eq!(persisted_receipt["receipt"], accepted["receipt"]);
    drop(app);

    let pilot = config.orchestration.pilot.as_mut().unwrap();
    pilot.budgets[0].max_attempts = 30;
    let profile = pilot
        .connection_profiles
        .iter_mut()
        .find(|profile| profile.id() == "fake")
        .unwrap();
    if let rushdino_common::PilotConnectionProfile::Fake {
        probe: Some(probe), ..
    } = profile
    {
        probe.account_id = "setup-v2".to_owned();
    }
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let (status, after_context_change) = request(
        app.clone(),
        "GET",
        &connections_path(&setup_work_id, ProbeTask::Planner),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after_context_change}");
    let changed_item = connection_item(&after_context_change, "fake");
    assert_ne!(changed_item["contextFingerprint"], fingerprint_v1);
    assert_eq!(changed_item["readiness"], "unknown");
    assert!(changed_item["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason["code"] == "evidence_stale"));
    assert_eq!(
        evidence(changed_item, first_invocation)["contextFingerprint"],
        fingerprint_v1
    );

    let (status, persisted_work) = request(app.clone(), "GET", &setup_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{persisted_work}");
    assert_eq!(persisted_work["deadline"], deadline);
    assert_eq!(persisted_work["budget"]["attemptsConsumed"], 1);
    assert_eq!(
        persisted_work["budget"]["limits"]["max_attempts"], 2,
        "configuration edits cannot reset an existing setup ledger"
    );

    let (second_command, second_receipt, second_observed) = submit_work_probe(
        app.clone(),
        &setup_work_id,
        "fake",
        ProbeTask::Planner,
        ProbeClass::Inference,
        Some("fixture-model"),
    )
    .await;
    assert_eq!(second_observed["state"], "completed");
    assert_eq!(second_receipt["receipt"]["operation"], "probe");
    let (status, full_budget) = request(app.clone(), "GET", &setup_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{full_budget}");
    assert_eq!(full_budget["deadline"], deadline);
    assert_eq!(full_budget["budget"]["attemptsConsumed"], 2);
    assert_eq!(full_budget["budget"]["limits"]["max_attempts"], 2);
    assert_eq!(full_budget["budget"]["tokensUsedKnown"], 1);

    let blocked = probe_command(
        Some(&setup_work_id),
        full_budget["workVersion"].as_u64().unwrap(),
        changed_item["contextFingerprint"].as_str().unwrap(),
        ProbeTask::Planner,
        ProbeClass::Tool,
        None,
    );
    let (status, blocked_response) =
        request(app.clone(), "POST", &probe_path("fake"), blocked).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked_response}");
    assert_eq!(blocked_response["error"], "attempt_limit_reached");
    let (status, final_work) = request(app.clone(), "GET", &setup_path, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{final_work}");
    assert_eq!(final_work["deadline"], deadline);
    assert_eq!(final_work["budget"]["attemptsConsumed"], 2);
    assert_eq!(
        launch_count(&fake),
        2,
        "the exhausted setup ledger must block another process launch"
    );

    let (status, second_receipt_read) = request(
        app,
        "GET",
        &format!(
            "{setup_path}/commands/{}",
            second_command["commandId"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{second_receipt_read}");
    assert_eq!(second_receipt_read["receipt"], second_receipt["receipt"]);
}

#[tokio::test]
async fn resume_post_expires_overdue_work_without_a_prior_status_read() {
    let home = tempfile::tempdir().unwrap();
    let executable = write_probe_executable(home.path(), "probe-deadline");
    let fake = fake_probe_config(home.path(), &executable, "deadline", 5_000);
    let mut config = fixture::config(home.path());
    setup_fake_profile(&mut config, "fake", fake.clone());
    set_budget_limits(&mut config, 30, 100, 1);
    let app = support::build_test_app(home.path(), config, credentials(SECRET)).await;

    let work = envelope();
    let work_id = work["workId"].as_str().unwrap().to_owned();
    let path = work_path(&work_id);
    let (status, admitted) = request(app.clone(), "POST", "/api/orchestration/works", work).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let original: sqlx::sqlite::SqliteRow =
        sqlx::query("SELECT state, reason, deadline_at FROM orchestration_works WHERE work_id=?")
            .bind(&work_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        original.try_get::<String, _>("state").unwrap(),
        "waiting_for_connection"
    );
    let deadline: String = original.try_get("deadline_at").unwrap();

    // The deadline is anchored at admission. No status endpoint is read between
    // admission and resume: the command path itself must persist expiry first.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    let resume = resume_command(1, "fake", ProbeTask::Planner);
    let resume_id = resume["commandId"].as_str().unwrap().to_owned();
    let (status, response) = request(app, "POST", &format!("{path}/commands"), resume).await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");
    assert_eq!(response["error"], "deadline_expired");

    let expired: sqlx::sqlite::SqliteRow = sqlx::query(
        "SELECT state, reason, deadline_at, work_version FROM orchestration_works WHERE work_id=?",
    )
    .bind(&work_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(expired.try_get::<String, _>("state").unwrap(), "failed");
    assert_eq!(
        expired.try_get::<String, _>("reason").unwrap(),
        "budget_exhausted"
    );
    assert_eq!(
        expired.try_get::<String, _>("deadline_at").unwrap(),
        deadline
    );
    assert_eq!(expired.try_get::<i64, _>("work_version").unwrap(), 2);

    let deadline_events: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_events WHERE work_id=? AND event_type='work_deadline_expired'",
    )
    .bind(&work_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(deadline_events, 1);
    let resume_receipts: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM orchestration_command_receipts WHERE work_id=? AND command_id=?",
    )
    .bind(&work_id)
    .bind(resume_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(resume_receipts, 0, "an expired resume must not be accepted");
    let reservations: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM orchestration_budget_ledger WHERE work_id=?")
            .bind(&work_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        reservations, 0,
        "expiry cannot consume or reserve an attempt"
    );
    assert_eq!(launch_count(&fake), 0, "resume must never invoke the probe");
}
