//! Learning reviews take completed and failed background sessions as evidence
//! and mark them, so the reviewer can discount a templated prompt.
//!
//! Failure modes this guards:
//! - a general session run (source `ui_action`, origin = the session) never enters the corpus;
//! - a failed Project Main run with a background origin is dropped, or its failed root trace has no Epoch;
//! - the background marker is missing from the episode the analyzer reads or from the saved evidence;
//! - a typed Main run is marked as background work;
//! - a Project run whose background origin belongs to another Project is admitted;
//! - the analyzer is not told what the marker means.
//!
//! Writes `$CARGO_TARGET_TMPDIR/background_learning.json`.
use crate::support::mock_provider::{setup, Mock};
use crate::support::server::{wait_until, write_artifact};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

const REPLY: &str = "Plain assistant reply.";
const TYPED_PROMPT: &str = "Typed Main request about the release.";
const GENERAL_PROMPT: &str = "Review this machine from the template.";
const PROJECT_PROMPT: &str = "Initialize this Project from the template.";

async fn finished(api: &crate::support::signed::Signed, id: &str) -> Value {
    api.get(&format!(
        "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
    ))
    .await
}

async fn submit(api: &crate::support::signed::Signed, path: &str, body: Value) -> String {
    let (status, run) = api.call(Method::POST, path, Some(body)).await;
    assert!(status.is_success(), "{path}: {run}");
    run["id"].as_str().expect("run id").to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn background_sessions_enter_learning_marked_and_typed_main_stays_unmarked() {
    let mock = Mock::new(REPLY.to_owned());
    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), mock.clone()).await;

    let typed = submit(
        &api,
        "/api/runs",
        json!({"message": TYPED_PROMPT, "conversationId": "desktop"}),
    )
    .await;
    assert_eq!(finished(&api, &typed).await["state"], "completed");

    let general = submit(
        &api,
        "/api/background-runs",
        json!({"message": GENERAL_PROMPT, "title": "Machine review", "kind": "machine_review"}),
    )
    .await;
    assert_eq!(finished(&api, &general).await["state"], "completed");

    let project = api
        .post("/api/projects", json!({"name": "Background learning"}))
        .await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    mock.failing.store(true, Ordering::Relaxed);
    let failed = submit(
        &api,
        "/api/background-runs",
        json!({"message": PROJECT_PROMPT, "title": "Initialize", "projectId": project_id}),
    )
    .await;
    let failed_run = finished(&api, &failed).await;
    mock.failing.store(false, Ordering::Relaxed);
    assert_eq!(failed_run["state"], "failed", "{failed_run}");

    for id in [&typed, &general, &failed] {
        wait_until("the root trace with its Epoch", || async {
            let roots: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM trace_spans t JOIN runtime_runs r ON r.trace_id=t.trace_id \
                 WHERE r.id=? AND t.parent_span_id IS NULL AND t.kind='request' \
                   AND t.status IN ('ok','error') AND t.epoch_id IS NOT NULL",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
            (roots == 1).then_some(())
        })
        .await;
    }
    let failed_root: String = sqlx::query_scalar(
        "SELECT t.status FROM trace_spans t JOIN runtime_runs r ON r.trace_id=t.trace_id \
         WHERE r.id=? AND t.parent_span_id IS NULL AND t.kind='request'",
    )
    .bind(&failed)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(failed_root, "error");

    let general_run = api.get(&format!("/api/runs/{general}")).await["snapshot"].clone();
    let typed_run = api.get(&format!("/api/runs/{typed}")).await["snapshot"].clone();
    let failed_input = failed_run["inputText"].as_str().expect("failed input");
    let findings = json!({"findings": [{
        "category": "non_compliance",
        "target": "general",
        "title": "Background and typed work are both reviewed",
        "explanation": "Three runs reached the review.",
        "suggestion": "Review how each run was carried out.",
        "evidence": [
            {"sourceId": format!("run:{typed}:output"), "quote": REPLY},
            {"sourceId": format!("run:{general}:output"), "quote": REPLY},
            {"sourceId": format!("run:{failed}:input"), "quote": PROJECT_PROMPT}
        ]
    }]});
    assert!(failed_input.contains(PROJECT_PROMPT), "{failed_run}");
    *mock.content.lock().unwrap() = findings.to_string();

    let (status, review) = api
        .call(Method::POST, "/api/learning-reviews", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(review["analyzedEpisodes"], 3, "{review}");

    let request = mock.requests.lock().unwrap().last().cloned().unwrap();
    let rubric = request["messages"][0]["content"].as_str().unwrap();
    assert!(rubric.contains("\"background\": true"), "{rubric}");
    let episodes: Vec<Value> =
        serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
    let episode = |id: &str| {
        episodes
            .iter()
            .find(|episode| episode["runId"] == id)
            .unwrap_or_else(|| panic!("run {id} is not in the analyzer input: {episodes:?}"))
    };
    assert_eq!(episode(&general)["background"], true);
    assert_eq!(episode(&failed)["background"], true);
    assert_eq!(episode(&failed)["projectId"], project_id);
    assert!(
        episode(&typed).get("background").is_none(),
        "typed Main run marked as background: {}",
        episode(&typed)
    );

    let evidence = review["findings"][0]["evidence"]
        .as_array()
        .expect("evidence");
    assert_eq!(evidence.len(), 3, "{review}");
    let marked = |id: &str| {
        evidence
            .iter()
            .find(|item| item["runId"] == id)
            .unwrap_or_else(|| panic!("no evidence for {id}: {review}"))
            .get("background")
            .and_then(Value::as_bool)
    };
    assert_eq!(marked(&general), Some(true));
    assert_eq!(marked(&failed), Some(true));
    assert_eq!(marked(&typed), None);

    let session: String = sqlx::query_scalar(
        "SELECT origin_conversation_id FROM runtime_run_projects WHERE run_id=?",
    )
    .bind(&failed)
    .fetch_one(&pool)
    .await
    .unwrap();
    let other = api
        .post("/api/projects", json!({"name": "Another Project"}))
        .await;
    sqlx::query("UPDATE conversations SET project_id=? WHERE id=?")
        .bind(other["id"].as_str().unwrap())
        .bind(&session)
        .execute(&pool)
        .await
        .unwrap();
    let (status, forged) = api
        .call(Method::POST, "/api/learning-reviews", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{forged}");
    assert_eq!(
        forged["analyzedEpisodes"], 2,
        "a background origin bound to another Project was admitted: {forged}"
    );

    write_artifact(
        "background_learning.json",
        &json!({
            "typedRun": typed_run,
            "generalRun": general_run,
            "failedProjectRun": failed_run,
            "analyzerEpisodes": episodes,
            "review": review,
            "reviewWithForgedOrigin": forged,
        }),
    );
}
