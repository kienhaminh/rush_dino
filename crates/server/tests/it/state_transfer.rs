//! A desktop moves a server's whole state to another one over the API: the source exports an
//! encrypted bundle, the target takes it as a state-import upload, stages it, and applies it when
//! it starts again (docs/features/operations.md, Moving state between servers).
//!
//! Failure modes this guards:
//! - the bundle downloaded from the source is not the one the target can open;
//! - the target loses its own operator secret or paired desktops to the source's;
//! - a state-import upload is finished like a chat attachment, into a folder bots can reach;
//! - a bundle with the wrong key is staged, or replaces anything;
//! - an import is applied while the server still runs on the old state.
use base64::Engine as _;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use super::pairing::serve_home;
use crate::support::{
    server::wait_until,
    signed::{path_of, Signed},
};

async fn job_done(api: &Signed, path: &str) -> Value {
    wait_until("the transfer job", || async {
        let job = api.get(path).await;
        (job["status"] != "running").then_some(job)
    })
    .await
}

async fn upload_bundle(api: &Signed, bundle: &[u8]) -> String {
    let started = api
        .post(
            "/api/uploads",
            json!({
                "files": [{"path": "state.rdstate", "size": bundle.len()}],
                "stateImport": true,
            }),
        )
        .await;
    let id = started["id"].as_str().unwrap().to_owned();
    let chunk = started["chunkBytes"].as_u64().unwrap() as usize;
    for (n, piece) in bundle.chunks(chunk).enumerate() {
        let url = format!("{}/api/uploads/{id}/files/0/{}", api.base, n * chunk);
        let response = reqwest::Client::new()
            .put(&url)
            .header(
                "authorization",
                api.authorization("PUT", &path_of(&url), piece),
            )
            .header("content-type", "application/octet-stream")
            .body(piece.to_vec())
            .send()
            .await
            .expect("piece");
        assert_eq!(response.status(), StatusCode::OK);
    }
    id
}

#[tokio::test]
async fn a_server_moves_its_state_to_another_through_the_api() {
    let source_home = tempfile::tempdir().unwrap();
    let (source, _source_state, source_secret) = serve_home(source_home.path()).await;
    let source_api = Signed::new(source.base.clone(), &source_secret);
    source_api
        .post(
            "/api/agents",
            json!({"name": "mover", "displayName": "Mover", "description": "made on the source", "greet": false}),
        )
        .await;
    std::fs::create_dir_all(source_home.path().join("documents")).unwrap();
    std::fs::write(source_home.path().join("documents/plan.md"), "the plan").unwrap();

    let key = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
    let started = source_api
        .post("/api/state/exports", json!({ "key": key }))
        .await;
    let job_path = format!("/api/state/exports/{}", started["id"].as_str().unwrap());
    let export = job_done(&source_api, &job_path).await;
    assert_eq!(export["status"], "ready", "{export}");
    assert!(export["manifest"]["counts"]["bots"].as_i64() >= Some(1));
    let download = source_api.get_raw(&format!("{job_path}/download")).await;
    assert_eq!(download.status(), StatusCode::OK);
    let bundle = download.bytes().await.unwrap().to_vec();
    assert_eq!(Some(bundle.len() as u64), export["bytes"].as_u64());

    let target_home = tempfile::tempdir().unwrap();
    let (mut target, target_state, target_secret) = serve_home(target_home.path()).await;
    let target_api = Signed::new(target.base.clone(), &target_secret);
    let health: Value = reqwest::get(format!("{}/healthz", target.base))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["state_format"], 1);

    // A state bundle is finished only by the import, never into a folder bots reach.
    let upload = upload_bundle(&target_api, &bundle).await;
    let (status, refused) = target_api
        .call(Method::POST, &format!("/api/uploads/{upload}/finish"), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    // The wrong key stages nothing.
    let wrong = base64::engine::general_purpose::STANDARD.encode([8u8; 32]);
    let started = target_api
        .post(
            "/api/state/imports",
            json!({ "uploadId": upload, "key": wrong }),
        )
        .await;
    let failed = job_done(
        &target_api,
        &format!("/api/state/imports/{}", started["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(failed["status"], "failed", "{failed}");
    assert!(
        failed["error"].as_str().unwrap().contains("wrong"),
        "{failed}"
    );
    assert_eq!(target_api.get("/api/state").await["pending"], false);

    let upload = upload_bundle(&target_api, &bundle).await;
    let started = target_api
        .post(
            "/api/state/imports",
            json!({ "uploadId": upload, "key": key }),
        )
        .await;
    let staged = job_done(
        &target_api,
        &format!("/api/state/imports/{}", started["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(staged["status"], "staged", "{staged}");
    assert_eq!(target_api.get("/api/state").await["pending"], true);
    // Nothing changed while the server runs on its state.
    let (status, _) = target_api
        .call(Method::GET, "/api/agents/mover", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The restart: the server stops, the next start applies the bundle before it opens the DB.
    target.stop().await;
    let db_path = target_state.config().db_path.clone();
    drop(target_state);
    let outcome = rushdino_server::state_transfer::apply_pending(target_home.path(), &db_path)
        .await
        .unwrap();
    assert!(
        matches!(
            outcome,
            rushdino_server::state_transfer::ApplyOutcome::Imported { .. }
        ),
        "{outcome:?}"
    );

    let (moved, _state, secret) = serve_home(target_home.path()).await;
    assert_eq!(
        secret, target_secret,
        "the target keeps its operator secret"
    );
    let moved_api = Signed::new(moved.base.clone(), &secret);
    let bot = moved_api.get("/api/agents/mover").await;
    assert_eq!(bot["description"], "made on the source", "{bot}");
    assert_eq!(
        std::fs::read_to_string(target_home.path().join("documents/plan.md")).unwrap(),
        "the plan"
    );
    let status = moved_api.get("/api/state").await;
    assert_eq!(status["pending"], false);
    assert_eq!(status["lastResult"]["ok"], true, "{status}");
}

#[tokio::test]
async fn a_hand_over_stays_paused_until_it_completes_or_resumes() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let api = Signed::new(server.base.clone(), &secret);
    let key = base64::engine::general_purpose::STANDARD.encode([9u8; 32]);

    let started = api
        .post(
            "/api/state/exports",
            json!({ "key": key, "handOver": true }),
        )
        .await;
    let export = job_done(
        &api,
        &format!("/api/state/exports/{}", started["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(export["status"], "ready", "{export}");
    assert_eq!(export["manifest"]["handOver"], true);
    assert_eq!(api.get("/api/state").await["handOver"]["state"], "paused");

    // Completing names the server that took the state.
    let (status, body) = api
        .call(
            Method::POST,
            "/api/state/hand-over",
            Some(json!({ "action": "complete" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let done = api
        .post(
            "/api/state/hand-over",
            json!({ "action": "complete", "target": "railway" }),
        )
        .await;
    assert_eq!(done["handOver"]["state"], "moved", "{done}");
    assert_eq!(done["handOver"]["target"], "railway");

    // A server that handed its work over resumes before it hands it over again.
    let (status, body) = api
        .call(
            Method::POST,
            "/api/state/exports",
            Some(json!({ "key": key, "handOver": true })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    api.post("/api/state/hand-over", json!({ "action": "resume" }))
        .await;
    assert!(api.get("/api/state").await["handOver"].is_null());
}
