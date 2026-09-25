#[path = "support/pilot_work.rs"]
mod fixture;
mod support;
use axum::http::StatusCode;
use fixture::*;
use serde_json::{json, Value};

#[tokio::test]
async fn concurrent_creates_and_replay_preserve_one_receipt_and_history() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(home.path(), config(home.path()), credentials(SECRET)).await;
    let command = envelope();
    let (first, second) = tokio::join!(
        request(
            app.clone(),
            "POST",
            "/api/orchestration/works",
            command.clone()
        ),
        request(
            app.clone(),
            "POST",
            "/api/orchestration/works",
            command.clone()
        )
    );
    assert!(
        matches!(
            (first.0, second.0),
            (StatusCode::ACCEPTED, StatusCode::OK) | (StatusCode::OK, StatusCode::ACCEPTED)
        ),
        "{first:?} {second:?}"
    );
    assert_eq!(first.1["receipt"], second.1["receipt"]);
    assert_eq!(first.1["workId"], command["workId"]);
    assert!(first.1["runId"].is_null());
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    let (s, snapshot) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(s, StatusCode::OK, "{snapshot}");
    assert_eq!(snapshot["state"], "waiting_for_connection");
    let (s, events) = request(
        app.clone(),
        "GET",
        &format!("{path}/events?after=0&limit=1"),
        Value::Null,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{events}");
    assert_eq!(events["items"].as_array().unwrap().len(), 1);
    assert_eq!(events["nextCursor"], 1);
    let (_, empty) = request(
        app.clone(),
        "GET",
        &format!("{path}/events?after=1&limit=1"),
        Value::Null,
    )
    .await;
    assert!(empty["items"].as_array().unwrap().is_empty());
    let (_, receipt) = request(
        app.clone(),
        "GET",
        &format!("{path}/commands/{}", command["commandId"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(receipt["receipt"], first.1["receipt"]);
    for field in [
        "request",
        "expectedWorkVersion",
        "schemaVersion",
        "expectedRevisionId",
    ] {
        let mut changed = command.clone();
        changed[field] = match field {
            "request" => json!("different"),
            "expectedRevisionId" => json!("different-revision"),
            _ => json!(2),
        };
        let (s, body) = request(app.clone(), "POST", "/api/orchestration/works", changed).await;
        assert_eq!(s, StatusCode::CONFLICT, "{field}: {body}");
    }
    for route in [
        path.replace("/orchestration/works/", "/runs/"),
        format!("/api/runs/{}/abort", command["workId"].as_str().unwrap()),
    ] {
        let method = if route.ends_with("abort") {
            "POST"
        } else {
            "GET"
        };
        let (s, body) = request(app.clone(), method, &route, Value::Null).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["code"], "pilot_id_requires_orchestration");
    }
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    for table in ["runtime_runs", "archived_workflow_runs"] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(n, 0);
    }
}

#[tokio::test]
async fn malformed_or_unauthorized_commands_never_receive_receipts() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(home.path(), config(home.path()), credentials(SECRET)).await;
    let command = envelope();
    let raw_body = serde_json::to_string(&command).unwrap();
    for raw_body in [
        raw_body.replacen('{', "{\"request\":\"duplicate\",", 1),
        raw_body.replacen('{', "{\"actor\":\"operator\",", 1),
        raw_body.replace("\"expectedWorkVersion\":0", "\"expectedWorkVersion\":NaN"),
    ] {
        let (status, body) = raw(
            app.clone(),
            "POST",
            "/api/orchestration/works",
            raw_body.into_bytes(),
            SECRET,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"], "invalid_work_envelope");
    }
    let (status, _) = raw(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        serde_json::to_vec(&command).unwrap(),
        "revoked-credential",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orchestration_works")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    for path in [
        path.clone(),
        format!("{path}/events"),
        format!("{path}/commands/{}", command["commandId"].as_str().unwrap()),
    ] {
        let (s, _) = raw(app.clone(), "GET", &path, vec![], "revoked-credential").await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn foreign_work_is_hidden_and_source_deletion_is_rejected() {
    let home = tempfile::tempdir().unwrap();
    let cfg = config(home.path());
    let app = support::build_test_app(home.path(), cfg, credentials(SECRET)).await;
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at) VALUES ('source','source','now','now')").execute(&pool).await.unwrap();
    let mut command = envelope();
    command["conversationId"] = json!("source");
    let (s, admitted) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        command.clone(),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{admitted}");
    let deletion = sqlx::query("DELETE FROM conversations WHERE id='source'")
        .execute(&pool)
        .await
        .expect_err("durable Work preserves its source conversation");
    assert!(deletion
        .to_string()
        .contains("conversation is referenced by durable Work"));
    let retained: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id='source')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(retained);
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    let (s, snapshot) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(snapshot["conversationId"], "source");
    let foreign = envelope();
    let foreign_id = foreign["workId"].as_str().unwrap();
    let foreign_command = foreign["commandId"].as_str().unwrap();
    // Seed foreign authority only in the fixture; no production identity injection API.
    sqlx::query("INSERT INTO orchestration_works (work_id, owner_id, command_id, request, objective, criteria_json, workspace_profile_id, base_ref, base_commit, scope_profile_id, budget_profile_id, conversation_id, policy_snapshot_json, budget_limits_json, deadline_at, state, reason, work_version, event_cursor, created_at, updated_at) SELECT ?, 'another-operator', ?, request, objective, criteria_json, workspace_profile_id, base_ref, base_commit, scope_profile_id, budget_profile_id, conversation_id, policy_snapshot_json, budget_limits_json, deadline_at, state, reason, work_version, event_cursor, created_at, updated_at FROM orchestration_works WHERE work_id=?")
        .bind(foreign_id).bind(foreign_command).bind(command["workId"].as_str().unwrap()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO orchestration_command_receipts (receipt_id,owner_id,work_id,command_id,operation,canonicalization_version,payload_digest,verdict,response_json,committed_at) SELECT ?, 'another-operator', ?, ?, operation,canonicalization_version,payload_digest,verdict,response_json,committed_at FROM orchestration_command_receipts WHERE work_id=?")
        .bind(uuid::Uuid::new_v4().to_string()).bind(foreign_id).bind(foreign_command).bind(command["workId"].as_str().unwrap()).execute(&pool).await.unwrap();
    let foreign_path = format!("/api/orchestration/works/{foreign_id}");
    for p in [
        foreign_path.clone(),
        format!("{foreign_path}/events"),
        format!("{foreign_path}/commands/{foreign_command}"),
    ] {
        let (s, _) = request(app.clone(), "GET", &p, Value::Null).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }
    let (s, _) = request(app, "POST", "/api/orchestration/works", foreign).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn missing_requirement_is_retained_and_disabled_admission_is_rejected() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(home.path(), config(home.path()), credentials(SECRET)).await;
    let mut command = envelope();
    command["request"] = json!("");
    let (s, result) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        command.clone(),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{result}");
    let (_, snapshot) = request(
        app,
        "GET",
        &format!(
            "/api/orchestration/works/{}",
            command["workId"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(snapshot["state"], "waiting_for_input");
    assert_eq!(snapshot["reason"], "requirement_missing");
    let home = tempfile::tempdir().unwrap();
    let mut cfg = config(home.path());
    let pilot = cfg.orchestration.pilot.as_mut().unwrap();
    pilot.enabled = false;
    pilot.exclusive = false;
    let app = support::build_test_app(home.path(), cfg, credentials(SECRET)).await;
    let (s, body) = request(app, "POST", "/api/orchestration/works", envelope()).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error"], "pilot_activation_required");
}

#[tokio::test]
async fn persistence_failure_rolls_back_work_and_receipt() {
    let home = tempfile::tempdir().unwrap();
    let app = support::build_test_app(home.path(), config(home.path()), credentials(SECRET)).await;
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("DROP TABLE orchestration_events")
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = request(app, "POST", "/api/orchestration/works", envelope()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"], "persistence_unavailable");
    for table in ["orchestration_works", "orchestration_command_receipts"] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "atomic rollback in {table}");
    }
}

#[tokio::test]
async fn expired_work_keeps_original_receipt_and_cannot_reset_its_deadline() {
    let home = tempfile::tempdir().unwrap();
    let mut cfg = config(home.path());
    cfg.orchestration.pilot.as_mut().unwrap().budgets[0].max_wall_time_seconds = 1;
    let app = support::build_test_app(home.path(), cfg, credentials(SECRET)).await;
    let command = envelope();
    let (s, receipt) = request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        command.clone(),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{receipt}");
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    let (_, before) = request(app.clone(), "GET", &path, Value::Null).await;
    // Deadline enforcement is driven by the authority worker without a GET mutation.
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let state: String =
            sqlx::query_scalar("SELECT state FROM orchestration_works WHERE work_id=?")
                .bind(command["workId"].as_str().unwrap())
                .fetch_one(&pool)
                .await
                .unwrap();
        if state == "failed" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "background deadline enforcement stalled"
        );
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    let (_, expired) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(expired["state"], "failed");
    assert_eq!(expired["reason"], "budget_exhausted");
    assert_eq!(expired["eventCursor"], 2);
    assert_eq!(expired["deadline"], before["deadline"]);
    let (s, replay) = request(app.clone(), "POST", "/api/orchestration/works", command).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(replay["receipt"], receipt["receipt"]);
    let (_, after) = request(app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(after, expired);
    let (_, events) = request(
        app,
        "GET",
        &format!("{path}/events?after=1&limit=1"),
        Value::Null,
    )
    .await;
    assert_eq!(events["nextCursor"], 2);
    assert_eq!(events["items"].as_array().unwrap().len(), 1);
}
