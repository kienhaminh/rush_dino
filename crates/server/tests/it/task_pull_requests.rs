//! A task's GitHub pull request through the operator API, against a stand-in for GitHub and the
//! GitHub connector's sign-in.
//!
//! - The board reads each linked pull request's status after a refresh.
//! - The task's dialog reads the whole review picture.
//! - Approving names the reviewed commit and lands in the task's history.
//! - Only a pull request the task links can be acted on, and empty words are refused before
//!   GitHub is asked.
use std::sync::{Arc, Mutex};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Method, Request, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{config::McpOAuthGrant, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::support;

const URL: &str = "https://github.com/acme/app/pull/7";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn pull() -> Value {
    json!({
        "id": "PR_7", "number": 7, "title": "Fix login", "url": URL,
        "state": "OPEN", "isDraft": false, "viewerDidAuthor": false,
        "updatedAt": "2026-12-18T00:00:00Z", "author": {"login": "bot-account"},
        "baseRefName": "main", "headRefName": "fix-login", "headRefOid": SHA,
        "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "reviewDecision": "REVIEW_REQUIRED",
        "lastCommit": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE"}}}]},
        "body": "Fixes login.", "additions": 3, "deletions": 1, "changedFiles": 1,
        "files": {"totalCount": 1, "nodes": [{"path": "src/login.rs", "additions": 3, "deletions": 1, "changeType": "MODIFIED"}]},
        "reviews": {"nodes": []}, "comments": {"nodes": []},
        "checkRuns": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": []}}}}]}
    })
}

async fn graphql(State(calls): State<Calls>, Json(body): Json<Value>) -> Json<Value> {
    calls
        .lock()
        .unwrap()
        .push(("/graphql".into(), body.clone()));
    let query = body["query"].as_str().unwrap_or_default();
    if query.contains("RushDinoTaskPulls") {
        return Json(json!({"data": {"viewer": {"login": "kien"}, "p0": {"pullRequest": pull()}}}));
    }
    Json(json!({"data": {"viewer": {"login": "kien"}, "repository": {"pullRequest": pull()}}}))
}

async fn reviews(State(calls): State<Calls>, Json(body): Json<Value>) -> Json<Value> {
    calls
        .lock()
        .unwrap()
        .push(("/repos/acme/app/pulls/7/reviews".into(), body));
    Json(json!({"id": 1}))
}

async fn send(app: &Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_linked_pull_request_is_tracked_read_and_reviewed() {
    let calls = Calls::default();
    let github = Router::new()
        .route("/graphql", post(graphql))
        .route("/repos/acme/app/pulls/7/reviews", post(reviews))
        .with_state(Arc::clone(&calls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, github).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    let mut credentials = CredentialsConfig::default();
    credentials.mcp_oauth.insert(
        "github".into(),
        McpOAuthGrant {
            url: "https://api.githubcopilot.com/mcp/".into(),
            issuer: "https://github.com/login/oauth".into(),
            resource: "https://api.githubcopilot.com/mcp".into(),
            client_id: "client".into(),
            client_secret: None,
            token_endpoint_auth_method: "client_secret_post".into(),
            token_endpoint: "https://github.com/login/oauth/access_token".into(),
            revocation_endpoint: None,
            access_token: "gho_fixture0123456789abcdef".into(),
            refresh_token: None,
            expires_at: None,
            scopes: Vec::new(),
        },
    );
    let (app, state) =
        support::build_test_app_with_state(home.path(), AppConfig::default(), credentials).await;
    state.use_github_for_tests(&base);

    let (_, created) = send(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"title": "Fix login"})),
    )
    .await;
    let task = format!("/api/tasks/{}", created["id"].as_str().unwrap());
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("{task}/evidence"),
        Some(json!({"url": URL})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    state.refresh_pull_requests_for_tests().await.unwrap();
    let (status, board) = send(&app, Method::GET, "/api/tasks/pull-requests", None).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    assert_eq!(
        board["account"],
        json!({"login": "kien", "source": "connector"})
    );
    assert_eq!(board["error"], Value::Null);
    let status = &board["pulls"][URL];
    assert_eq!(
        (
            &status["stage"],
            &status["checks"],
            &status["review"],
            &status["merge"]
        ),
        (
            &json!("open"),
            &json!("failing"),
            &json!("review_required"),
            &json!("blocked")
        )
    );

    let encoded = URL.replace(':', "%3A").replace('/', "%2F");
    let (status, detail) = send(
        &app,
        Method::GET,
        &format!("{task}/pull-request?url={encoded}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["body"], "Fixes login.");
    assert_eq!(detail["canReview"], true);
    assert_eq!(detail["sha"], SHA);

    let (status, done) = send(
        &app,
        Method::POST,
        &format!("{task}/pull-request/review"),
        Some(json!({"url": URL, "sha": SHA, "event": "approve"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done, json!({"ok": true, "noteSaved": true}));
    assert!(calls.lock().unwrap().contains(&(
        "/repos/acme/app/pulls/7/reviews".to_owned(),
        json!({"commit_id": SHA, "event": "APPROVE"})
    )));
    let (_, notes) = send(&app, Method::GET, &format!("{task}/notes"), None).await;
    assert!(
        notes
            .to_string()
            .contains(&format!("Operator approved {URL} at {SHA}.")),
        "{notes}"
    );

    // Refreshes run in the background after each action; count only the actions.
    let actions = || {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path != "/graphql")
            .count()
    };
    let before = actions();
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("{task}/pull-request/review"),
        Some(json!({"url": "https://github.com/acme/app/pull/8", "sha": SHA, "event": "approve"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        Method::POST,
        &format!("{task}/pull-request/comment"),
        Some(json!({"url": URL, "body": "   "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(actions(), before, "refused before GitHub");
    server.abort();
}
