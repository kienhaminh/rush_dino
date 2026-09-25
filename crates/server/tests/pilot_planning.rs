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
use probes::{planner_launch_count, probe_launch_count, work_path};
use serde_json::Value;

#[tokio::test]
async fn resume_admits_one_fixture_plan_as_an_immutable_revision_without_launching_a_coder() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "ready").await;
    let before = snapshot(app.clone(), &work_id).await;
    let deadline = before["deadline"].clone();

    // Two concurrent exact submissions of one resume produce one receipt and one launch.
    let body = resume_body(&before);
    let (first, second) = tokio::join!(
        resume(app.clone(), &work_id, body.clone()),
        resume(app.clone(), &work_id, body.clone())
    );
    let mut statuses = [first.0, second.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::ACCEPTED],
        "{first:?} {second:?}"
    );
    assert_eq!(first.1["receipt"], second.1["receipt"]);
    assert_eq!(first.1["state"], "queued");

    let work = wait_for_planning(app.clone(), &work_id).await;
    assert_eq!(work["state"], "waiting_for_connection", "{work}");
    assert_eq!(work["reason"], "code_connection_not_ready");
    assert_eq!(
        work["deadline"], deadline,
        "planning never resets the deadline"
    );
    let revision_id = work["revisionId"].as_str().unwrap();
    let run_id = work["runId"].as_str().unwrap();
    assert!(revision_id.starts_with("rev_") && run_id.starts_with("run_"));

    let attempts = work["planning"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1, "{work}");
    let attempt = &attempts[0];
    assert_eq!(attempt["state"], "plan_admitted");
    assert_eq!(attempt["launchState"], "completed");
    assert_eq!(attempt["processRecorded"], true);
    assert_eq!(attempt["revisionId"], revision_id);
    assert_eq!(attempt["requestedModel"], "fixture-model");
    assert_eq!(attempt["effectiveModel"], "fixture-model");
    assert_eq!(attempt["effectiveModelKnown"], true);
    assert_eq!(attempt["synthetic"], true);

    let budget = &work["budget"];
    assert_eq!(budget["planningAttemptsConsumed"], 1);
    assert_eq!(budget["attemptsConsumed"], 7, "six probes plus one planner");
    assert_eq!(budget["activeProcesses"], 0);
    assert_eq!(
        budget["tokensUsedKnown"], 6,
        "inference probe plus planner usage"
    );
    assert_eq!(budget["tokensReserved"], 0);

    let (status, plan) = request(
        app.clone(),
        "GET",
        &format!("{}/plan", work_path(&work_id)),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    let revision = &plan["revision"];
    assert_eq!(revision["revisionId"], revision_id);
    assert_eq!(revision["ordinal"], 1);
    assert_eq!(revision["planSchemaVersion"], 1);
    assert_eq!(revision["synthetic"], true);
    assert_eq!(revision["plannerAttemptId"], attempt["attemptId"]);
    assert_eq!(revision["run"]["runId"], run_id);
    assert_eq!(revision["run"]["state"], "scheduled");
    assert_eq!(revision["criteria"], before["criteria"]);
    assert_eq!(revision["policySnapshot"], before["policySnapshot"]);
    let roles: Vec<_> = revision["plan"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["code", "test", "review"]);

    let types = event_types(&events(app.clone(), &work_id).await);
    for expected in [
        "work_resumed",
        "planning_attempt_intent",
        "invocation_result_recorded",
        "revision_admitted",
        "run_scheduled",
    ] {
        assert!(types.iter().any(|t| t == expected), "{expected}: {types:?}");
    }

    // Exact replay returns the original receipt without repeating CAS or launch.
    let (status, replay) = resume(app.clone(), &work_id, body).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["receipt"], first.1["receipt"]);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let after = snapshot(app.clone(), &work_id).await;
    assert_eq!(after["workVersion"], work["workVersion"]);
    assert_eq!(after["budget"], work["budget"]);
    assert_eq!(planner_launch_count(&fake), 1);
    assert_eq!(
        probe_launch_count(&fake),
        6,
        "no coder or extra probe launched"
    );

    // Revisions are immutable evidence even for a direct writer.
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        home.path().join("data.db").display()
    ))
    .await
    .unwrap();
    let tamper = sqlx::query("UPDATE orchestration_revisions SET plan_json='{}'")
        .execute(&pool)
        .await;
    assert!(tamper.is_err(), "admitted revision must be immutable");
}

#[tokio::test]
async fn an_invalid_plan_gets_one_bounded_repair_charged_to_the_work() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-repair").await;
    let before = snapshot(app.clone(), &work_id).await;
    let (status, _) = resume(app.clone(), &work_id, resume_body(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let work = wait_for_planning(app.clone(), &work_id).await;

    let attempts = work["planning"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2, "{work}");
    assert_eq!(attempts[0]["state"], "plan_rejected");
    assert_eq!(attempts[0]["outcomeCode"], "plan_invalid");
    assert!(attempts[0]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "review_stage_missing"));
    assert_eq!(attempts[1]["state"], "plan_admitted");
    assert_eq!(attempts[1]["repairOf"], attempts[0]["attemptId"]);
    assert_eq!(work["state"], "waiting_for_connection");
    assert_eq!(work["budget"]["planningAttemptsConsumed"], 2);
    assert_eq!(
        work["budget"]["tokensUsedKnown"], 11,
        "failed attempt usage counts"
    );
    assert_eq!(planner_launch_count(&fake), 2);
}

#[tokio::test]
async fn repeated_invalid_plans_exhaust_planning_and_resume_cannot_reset_the_limit() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-invalid").await;
    let before = snapshot(app.clone(), &work_id).await;
    let (status, _) = resume(app.clone(), &work_id, resume_body(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let work = wait_for_planning(app.clone(), &work_id).await;

    assert_eq!(work["state"], "waiting_for_input", "{work}");
    assert_eq!(work["reason"], "budget_exhausted");
    assert!(work["revisionId"].is_null());
    let attempts = work["planning"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2, "bounded by max_planning_attempts");
    for attempt in attempts {
        assert_eq!(attempt["state"], "plan_rejected");
        assert!(attempt["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "dependency_cycle"));
    }
    assert_eq!(work["budget"]["planningAttemptsConsumed"], 2);
    let types = event_types(&events(app.clone(), &work_id).await);
    assert!(types.iter().any(|t| t == "planning_exhausted"), "{types:?}");

    let (status, retry) = resume(app.clone(), &work_id, resume_body(&work)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{retry}");
    assert_eq!(retry["error"], "planning_attempt_limit_reached");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(planner_launch_count(&fake), 2);
    let after = snapshot(app, &work_id).await;
    assert_eq!(after["budget"], work["budget"]);
}

#[tokio::test]
async fn malformed_and_forbidden_planner_output_fails_closed_without_leaking_sentinels() {
    let _serial = serial().await;
    for (mode, code, sentinel) in [
        (
            "plan-malformed",
            "invalid_planner_reply",
            "PLAN_STDOUT_SECRET_SENTINEL",
        ),
        (
            "plan-forbidden",
            "plan_invalid",
            "PLAN_FORBIDDEN_SECRET_SENTINEL",
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let Planned { app, work_id, .. } = qualified_work(home.path(), mode).await;
        let before = snapshot(app.clone(), &work_id).await;
        resume(app.clone(), &work_id, resume_body(&before)).await;
        let work = wait_for_planning(app.clone(), &work_id).await;
        assert_eq!(work["state"], "waiting_for_input", "{work}");
        let attempts = work["planning"]["attempts"].as_array().unwrap();
        // Unknown usage from a malformed reply stays held, so repair may not fit the budget.
        assert!(!attempts.is_empty() && attempts.len() <= 2, "{work}");
        assert!(attempts.iter().all(|a| a["outcomeCode"] == code), "{work}");
        if mode == "plan-forbidden" {
            assert_eq!(attempts[0]["diagnostics"][0]["code"], "forbidden_command");
        }
        let (_, plan) = request(
            app.clone(),
            "GET",
            &format!("{}/plan", work_path(&work_id)),
            Value::Null,
        )
        .await;
        let public = format!("{work}{plan}{:?}", events(app.clone(), &work_id).await);
        for secret in [sentinel, "PLAN_STDERR_SECRET_SENTINEL"] {
            assert!(!public.contains(secret), "{secret} leaked through {mode}");
        }
        for file in ["data.db", "data.db-wal"] {
            let persisted = std::fs::read(home.path().join(file)).unwrap_or_default();
            assert!(
                !String::from_utf8_lossy(&persisted).contains(sentinel),
                "{sentinel} persisted in {file}"
            );
        }
    }
}

#[tokio::test]
async fn unknown_effective_model_stays_distinct_and_overused_tokens_are_not_refunded() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, work_id, .. } = qualified_work(home.path(), "plan-no-model").await;
    let before = snapshot(app.clone(), &work_id).await;
    resume(app.clone(), &work_id, resume_body(&before)).await;
    let work = wait_for_planning(app.clone(), &work_id).await;
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "plan_admitted", "{work}");
    assert_eq!(attempt["requestedModel"], "fixture-model");
    assert!(attempt["effectiveModel"].is_null());
    assert_eq!(attempt["effectiveModelKnown"], false);
    assert_eq!(work["planning"]["revision"]["effectiveModelKnown"], false);
    assert_eq!(work["planning"]["revision"]["synthetic"], true);

    let home = tempfile::tempdir().unwrap();
    let Planned { app, work_id, .. } = qualified_work(home.path(), "plan-overuse").await;
    let before = snapshot(app.clone(), &work_id).await;
    resume(app.clone(), &work_id, resume_body(&before)).await;
    let work = wait_for_planning(app.clone(), &work_id).await;
    let attempts = work["planning"]["attempts"].as_array().unwrap();
    assert!(attempts
        .iter()
        .all(|a| a["outcomeCode"] == "planner_usage_exceeded"));
    let limit = attempts[0]["tokenLimit"].as_u64().unwrap();
    let used = work["budget"]["tokensUsedKnown"].as_u64().unwrap();
    assert!(
        used > limit,
        "reported usage is charged, never refunded: {work}"
    );
    assert_eq!(work["state"], "waiting_for_input");
}

#[tokio::test]
async fn a_context_change_before_intent_rejects_resume_with_no_reservation_or_launch() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "ready").await;
    std::fs::write(fake.config_dir.join("settings.json"), "{}").unwrap();
    let before = snapshot(app.clone(), &work_id).await;
    let (status, rejected) = resume(app.clone(), &work_id, resume_body(&before)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    let after = snapshot(app.clone(), &work_id).await;
    assert_eq!(after["budget"]["planningAttemptsConsumed"], 0);
    assert!(after["planning"]["attempts"].as_array().unwrap().is_empty());
    assert_eq!(planner_launch_count(&fake), 0);

    // Requalifying the changed context permits exactly one planning launch.
    qualify(app.clone(), &work_id).await;
    let current = snapshot(app.clone(), &work_id).await;
    let (status, _) = resume(app.clone(), &work_id, resume_body(&current)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let work = wait_for_planning(app, &work_id).await;
    assert_eq!(work["planning"]["attempts"][0]["state"], "plan_admitted");
    assert_eq!(planner_launch_count(&fake), 1);
}

#[tokio::test]
async fn a_late_proposal_cannot_replace_a_work_that_moved_on() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-hold").await;
    let before = snapshot(app.clone(), &work_id).await;
    resume(app.clone(), &work_id, resume_body(&before)).await;
    probes::wait_until(
        || async { fake.home.join("plan-started").exists() },
        std::time::Duration::from_secs(5),
        "planner start",
    )
    .await;

    // Simulate a competing authority transition (the #44 cancel fence) landing first.
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        home.path().join("data.db").display()
    ))
    .await
    .unwrap();
    sqlx::query("UPDATE orchestration_works SET state='cancelling',reason='cancel_requested' WHERE work_id=?")
        .bind(&work_id)
        .execute(&pool)
        .await
        .unwrap();
    std::fs::write(fake.home.join("plan-release"), "go").unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let work = loop {
        let work = snapshot(app.clone(), &work_id).await;
        if work["planning"]["attempts"][0]["state"] != "pending" {
            break work;
        }
        assert!(std::time::Instant::now() < deadline, "{work}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let attempt = &work["planning"]["attempts"][0];
    assert_eq!(attempt["state"], "plan_stale", "{work}");
    assert!(
        attempt["proposalDigest"].is_string(),
        "late proposal archived"
    );
    assert_eq!(work["state"], "cancelling");
    assert!(work["revisionId"].is_null());
    assert!(work["planning"]["revision"].is_null());
    let types = event_types(&events(app, &work_id).await);
    assert!(types.iter().any(|t| t == "planning_proposal_stale"));
}

#[tokio::test]
async fn a_context_change_after_repair_intent_releases_only_with_no_launch_proof() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    let Planned { app, fake, work_id } = qualified_work(home.path(), "plan-repair-hold").await;
    let before = snapshot(app.clone(), &work_id).await;
    resume(app.clone(), &work_id, resume_body(&before)).await;
    probes::wait_until(
        || async { fake.home.join("plan-started").exists() },
        std::time::Duration::from_secs(5),
        "first planner start",
    )
    .await;
    // The first attempt will be rejected; its repair intent commits in the same
    // transaction, then the pre-spawn context check observes this change.
    std::fs::write(fake.config_dir.join("rotated.json"), "{}").unwrap();
    std::fs::write(fake.home.join("plan-release"), "go").unwrap();
    let work = wait_for_planning(app.clone(), &work_id).await;

    let attempts = work["planning"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2, "{work}");
    assert_eq!(attempts[0]["state"], "plan_rejected");
    let repair = &attempts[1];
    assert_eq!(repair["state"], "no_launch", "{work}");
    assert_eq!(repair["launchState"], "no_launch");
    assert_eq!(repair["processRecorded"], false);
    assert_eq!(repair["outcomeCode"], "connection_context_changed");
    assert_eq!(work["state"], "waiting_for_connection");
    assert_eq!(work["reason"], "connection_context_changed");
    let budget = &work["budget"];
    assert_eq!(
        budget["tokensReserved"], 0,
        "proven no-launch releases its hold"
    );
    assert_eq!(
        budget["planningAttemptsConsumed"], 2,
        "the attempt still counts"
    );
    assert_eq!(planner_launch_count(&fake), 1);
}

#[tokio::test]
async fn a_queued_work_without_a_binding_is_held_without_stalling_newer_work() {
    let _serial = serial().await;
    let home = tempfile::tempdir().unwrap();
    // The older Work sits queued with no durable binding, as a pre-binding resume left it.
    let executable = probes::write_probe_executable(home.path(), "fixture-shared");
    let fake = probes::fake_probe_config(home.path(), &executable, "ready", 5_000);
    let mut config = fixture::config(home.path());
    probes::setup_fake_profile(&mut config, "fake", fake.clone());
    probes::set_budget_limits(&mut config, 30, 100, 300);
    let app =
        support::build_test_app(home.path(), config, fixture::credentials(fixture::SECRET)).await;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let work = fixture::envelope();
        let (status, _) = request(
            app.clone(),
            "POST",
            "/api/orchestration/works",
            work.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        ids.push(work["workId"].as_str().unwrap().to_owned());
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let (stale, fresh) = (&ids[0], &ids[1]);
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        home.path().join("data.db").display()
    ))
    .await
    .unwrap();
    sqlx::query(
        "UPDATE orchestration_works SET state='queued',reason='connection_ready' WHERE work_id=?",
    )
    .bind(stale)
    .execute(&pool)
    .await
    .unwrap();

    qualify(app.clone(), fresh).await;
    let before = snapshot(app.clone(), fresh).await;
    let (status, _) = resume(app.clone(), fresh, resume_body(&before)).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let planned = wait_for_planning(app.clone(), fresh).await;
    assert!(planned["revisionId"].is_string(), "{planned}");

    let held = snapshot(app, stale).await;
    assert_eq!(held["state"], "waiting_for_connection", "{held}");
    assert_eq!(held["reason"], "connection_binding_missing");
    assert!(held["planning"]["attempts"].as_array().unwrap().is_empty());
    assert_eq!(planner_launch_count(&fake), 1);
}
