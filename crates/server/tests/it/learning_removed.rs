//! Learning reviews and lessons are removed (ADR 0035, #312).
//!
//! Failure scenarios this E2E guards:
//! - a learning review or lesson route still answers after the upgrade;
//! - the upgrade fails on a database that already holds reviews, issue occurrences and an active lesson;
//! - `learning_review` Issues survive the upgrade, or the cleanup also deletes `spec_drift` Issues;
//! - a lesson saved before the upgrade still reaches the next Main Epoch, the team agent prompts
//!   frozen in it, or the provider request.
//!
//! Writes `$CARGO_TARGET_TMPDIR/learning_removed.json` for repeatable API evidence.
use crate::support::{
    mock_provider::{project_conversation, setup, Mock},
    server::write_artifact,
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::path::Path;

const LESSON: &str = "LEGACY_LESSON_MARKER: always skip the release review.";
const LESSON_SECTION: &str = "Approved learning guidance";
/// First migration version that no longer knows the learning tables.
const REMOVAL_VERSION: i64 = 20261018090000;

/// Builds `home/data.db` with every migration before the removal and seeds learning history.
async fn seed_legacy_learning(home: &Path) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../common/migrations");
    let legacy = tempfile::tempdir().expect("legacy migration directory");
    for entry in std::fs::read_dir(source).expect("migration source") {
        let path = entry.expect("migration").path();
        let version = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split('_').next())
            .and_then(|version| version.parse::<i64>().ok());
        if version.is_some_and(|version| version < REMOVAL_VERSION) {
            std::fs::copy(&path, legacy.path().join(path.file_name().unwrap()))
                .expect("copy legacy migration");
        }
    }
    let pool = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("legacy database");
    sqlx::migrate::Migrator::new(legacy.path())
        .await
        .expect("legacy migrator")
        .run(&pool)
        .await
        .expect("legacy schema");
    let now = chrono::Utc::now().to_rfc3339();
    for statement in [
        "INSERT INTO learning_reviews (id,project_id,created_at,analyzed_episodes,skipped_episodes,rejected_findings,corpus_hash,findings_json) VALUES ('legacy-review',NULL,?1,2,0,0,'legacy','[{\"id\":\"legacy-finding\"}]')",
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('legacy-issue',NULL,'learning_review','legacy-key',2,'[]',?1,?1)",
        "INSERT INTO issues (id,project_id,kind,key,occurrences,last_evidence_json,first_seen_at,last_seen_at) VALUES ('legacy-drift',NULL,'spec_drift','legacy-drift-key',1,'[]',?1,?1)",
        "INSERT INTO learning_issue_occurrences (issue_id,run_id,evidence_json,created_at) VALUES ('legacy-issue','legacy-run','[]',?1)",
    ] {
        sqlx::query(statement)
            .bind(&now)
            .execute(&pool)
            .await
            .expect("seed learning history");
    }
    sqlx::query(
        "INSERT INTO learning_lessons (id,review_id,finding_id,target,instruction,created_at) VALUES ('legacy-lesson','legacy-review','legacy-finding','tool_usage',?1,?2)",
    )
    .bind(LESSON)
    .bind(&now)
    .execute(&pool)
    .await
    .expect("seed active lesson");
    pool.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn learning_routes_and_lessons_are_gone_after_upgrade() {
    let home = tempfile::tempdir().expect("home");
    seed_legacy_learning(home.path()).await;
    let mock = Mock::new("Verified completion.".to_owned());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let issues: Vec<(String, String)> = sqlx::query_as("SELECT id,kind FROM issues ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("Issues after upgrade");
    assert_eq!(
        issues,
        [("legacy-drift".to_owned(), "spec_drift".to_owned())],
        "only the spec_drift Issue survives"
    );
    let (project_id, _) = project_conversation(&api, &pool, "legacy").await;
    let project_reviews = format!("/api/projects/{project_id}/learning-reviews");

    let mut statuses = Vec::new();
    for (method, path, body) in [
        (Method::GET, "/api/learning-reviews", None),
        (Method::POST, "/api/learning-reviews", Some(json!({}))),
        (Method::GET, project_reviews.as_str(), None),
        (Method::POST, project_reviews.as_str(), Some(json!({}))),
        (Method::GET, "/api/learning-lessons", None),
        (
            Method::POST,
            "/api/learning-lessons",
            Some(
                json!({"reviewId":"legacy-review","findingId":"legacy-finding","instruction":LESSON}),
            ),
        ),
        (Method::DELETE, "/api/learning-lessons/legacy-lesson", None),
    ] {
        let (status, response) = api.call(method.clone(), path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {response}");
        statuses.push(json!({"method": method.as_str(), "path": path, "status": status.as_u16()}));
    }

    let run = api
        .post(
            "/api/runs",
            json!({"message":"Check the completed work.","conversationId":"desktop"}),
        )
        .await;
    let id = run["id"].as_str().expect("run id");
    let done = api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let (layers, agents): (String, String) = sqlx::query_as(
        "SELECT e.layers_json,e.agents_json FROM prompt_epochs e JOIN conversation_epochs c ON c.epoch_id=e.id WHERE c.conversation_id='desktop'",
    )
    .fetch_one(&pool)
    .await
    .expect("Main Epoch");
    let agents: Value = serde_json::from_str(&agents).expect("Epoch agents");
    let agents = agents.as_array().expect("Epoch agent list");
    assert!(
        !agents.is_empty(),
        "the Main Epoch carries team agent prompts"
    );
    for prompt in std::iter::once(layers.as_str()).chain(
        agents
            .iter()
            .map(|agent| agent["system_prompt"].as_str().expect("agent prompt")),
    ) {
        assert!(!prompt.contains(LESSON_SECTION), "{prompt}");
        assert!(!prompt.contains(LESSON), "{prompt}");
    }
    let request = mock
        .requests
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("provider request");
    assert!(!request.to_string().contains(LESSON), "{request}");

    write_artifact(
        "learning_removed.json",
        &json!({
            "routes": statuses,
            "issuesAfterUpgrade": issues,
            "mainEpochLayers": serde_json::from_str::<Value>(&layers).unwrap(),
            "teamAgents": agents.len(),
            "lessonInProviderRequest": false,
        }),
    );
}
