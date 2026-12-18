//! The service against a stand-in for GitHub: tracking, the dialog's picture and the actions.
use std::sync::Mutex;

use axum::{
    extract::{Path as UrlPath, State},
    http::StatusCode,
    routing::post,
    Json, Router,
};
use rushdino_common::{config::McpOAuthGrant, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use super::*;
use crate::{
    github::pulls::tests::{raw, SHA},
    mcp_manager::connectors::GITHUB_ISSUER,
};

const PR1: &str = "https://github.com/acme/app/pull/1";
const PR2: &str = "https://github.com/acme/app/pull/2";

#[derive(Default)]
struct Mock {
    /// Pull requests by number, as the `Status` fragment answers them.
    pulls: Mutex<serde_json::Map<String, Value>>,
    /// Every request: its path and body.
    calls: Mutex<Vec<(String, Value)>>,
}

impl Mock {
    fn set(&self, number: u64, pull: Value) {
        self.pulls.lock().unwrap().insert(number.to_string(), pull);
    }

    fn calls(&self) -> Vec<(String, Value)> {
        self.calls.lock().unwrap().clone()
    }
}

async fn graphql(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Json<Value> {
    mock.calls
        .lock()
        .unwrap()
        .push(("/graphql".into(), body.clone()));
    let query = body["query"].as_str().unwrap_or_default();
    let pulls = mock.pulls.lock().unwrap().clone();
    if query.contains("RushDinoTaskPulls") {
        let mut data = serde_json::Map::new();
        data.insert("viewer".into(), json!({"login": "kien"}));
        let mut i = 0;
        while let Some(number) = body["variables"][format!("x{i}")].as_u64() {
            let pull = pulls.get(&number.to_string()).cloned();
            data.insert(
                format!("p{i}"),
                pull.map_or(Value::Null, |pull| json!({ "pullRequest": pull })),
            );
            i += 1;
        }
        return Json(json!({ "data": data, "errors": [] }));
    }
    if query.contains("RushDinoPull(") {
        let mut pull = pulls["1"].clone();
        let extra = json!({
            "body": "Fixes the login bug.", "additions": 10, "deletions": 2, "changedFiles": 1,
            "files": {"totalCount": 1, "nodes": [{"path": "src/login.rs", "additions": 10, "deletions": 2, "changeType": "MODIFIED"}]},
            "reviews": {"nodes": [{"author": {"login": "rev"}, "state": "CHANGES_REQUESTED", "body": "Add a test.", "submittedAt": "2026-12-18T01:00:00Z"}]},
            "comments": {"nodes": [{"author": null, "body": "Thanks", "createdAt": "2026-12-18T02:00:00Z"}]},
            "checkRuns": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "ci", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://github.com/acme/app/actions/runs/1"}
            ]}}}}]}
        });
        for (key, value) in extra.as_object().unwrap() {
            pull[key] = value.clone();
        }
        return Json(
            json!({"data": {"viewer": {"login": "kien"}, "repository": {"pullRequest": pull}}}),
        );
    }
    if query.contains("RushDinoPullId") {
        return Json(
            json!({"data": {"repository": {"pullRequest": {"id": "PR_1", "isDraft": true}}}}),
        );
    }
    if query.contains("RushDinoReady") {
        assert_eq!(body["variables"]["id"], "PR_1");
        return Json(
            json!({"data": {"markPullRequestReadyForReview": {"pullRequest": {"isDraft": false}}}}),
        );
    }
    Json(json!({"errors": [{"message": "unknown query"}]}))
}

async fn rest(
    State(mock): State<Arc<Mock>>,
    UrlPath((kind, number, action)): UrlPath<(String, u64, String)>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    mock.calls
        .lock()
        .unwrap()
        .push((format!("/repos/acme/app/{kind}/{number}/{action}"), body));
    if number == 2 && action == "reviews" {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(
                json!({"message": "Unprocessable Entity", "errors": ["Review Can not approve your own pull request"]}),
            ),
        );
    }
    let status = match action.as_str() {
        "comments" => StatusCode::CREATED,
        "update-branch" => StatusCode::ACCEPTED,
        _ => StatusCode::OK,
    };
    (status, Json(json!({"id": 1})))
}

struct Fixture {
    github: Arc<GithubService>,
    pool: Arc<SqlitePool>,
    mock: Arc<Mock>,
    _dir: tempfile::TempDir,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn fixture(signed_in: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config.toml");
    let credentials_path = dir.path().join("credentials.toml");
    AppConfig::default().save_to_path(&config).unwrap();
    let mut credentials = CredentialsConfig::default();
    if signed_in {
        credentials.mcp_oauth.insert(
            "github".into(),
            McpOAuthGrant {
                url: "https://api.githubcopilot.com/mcp/".into(),
                issuer: GITHUB_ISSUER.into(),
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
    }
    credentials.save_to_path(&credentials_path).unwrap();
    let github = Arc::new(GithubService::new(Arc::new(ConfigStore::new(
        config,
        credentials_path,
    ))));
    let mock = Arc::new(Mock::default());
    let app = Router::new()
        .route("/graphql", post(graphql))
        .route(
            "/repos/acme/app/:kind/:number/:action",
            post(rest).put(rest),
        )
        .with_state(Arc::clone(&mock));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    github.use_github_for_tests(&base, None, false);
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query("INSERT INTO bot_tasks(id,title,created_at,updated_at) VALUES ('t','Fix login',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
        .execute(pool.as_ref())
        .await
        .unwrap();
    Fixture {
        github,
        pool,
        mock,
        _dir: dir,
        server,
    }
}

async fn link(fixture: &Fixture, urls: &[&str]) {
    let urls: Vec<String> = urls.iter().map(|url| (*url).to_owned()).collect();
    task_evidence::record(&fixture.pool, "t", None, &urls)
        .await
        .unwrap();
}

async fn notes(fixture: &Fixture) -> Vec<String> {
    BotTaskStore::new(Arc::clone(&fixture.pool))
        .notes("t")
        .await
        .unwrap()
        .into_iter()
        .map(|note| note.body)
        .collect()
}

#[tokio::test]
async fn tracking_notes_changes_and_records_a_merge_done_on_github() {
    let fixture = fixture(true).await;
    link(&fixture, &[PR1, PR2]).await;
    fixture.mock.set(1, raw(1, "OPEN", Some("PENDING"), None));

    fixture.github.refresh(&fixture.pool).await.unwrap();
    let view = fixture.github.tracked();
    assert_eq!(
        view.account,
        Some(tracker::Account {
            login: "kien".into(),
            source: account::TokenSource::Connector
        })
    );
    assert_eq!(view.error, None);
    assert_eq!(view.pulls.keys().collect::<Vec<_>>(), [PR1]);
    assert_eq!(view.pulls[PR1].checks, Some(pulls::Checks::Pending));
    assert!(
        notes(&fixture).await.is_empty(),
        "the first reading only sets the start"
    );

    fixture.mock.set(
        1,
        raw(1, "OPEN", Some("FAILURE"), Some("CHANGES_REQUESTED")),
    );
    fixture.github.refresh(&fixture.pool).await.unwrap();
    assert_eq!(
        notes(&fixture).await,
        [
            "Pull request acme/app#1 has failing checks.",
            "Pull request acme/app#1 got a request for changes."
        ]
    );

    fixture
        .mock
        .set(1, raw(1, "MERGED", Some("SUCCESS"), Some("APPROVED")));
    fixture.github.refresh(&fixture.pool).await.unwrap();
    fixture.github.refresh(&fixture.pool).await.unwrap();
    let notes = notes(&fixture).await;
    assert_eq!(
        notes.last().map(String::as_str),
        Some("Pull request acme/app#1 was merged on GitHub.")
    );
    assert_eq!(notes.len(), 3, "a merge is recorded once");
    let linked = task_evidence::linked_pulls(&fixture.pool, 10)
        .await
        .unwrap();
    assert!(linked.iter().any(|link| link.url == PR1 && link.merged));
}

#[tokio::test]
async fn no_linked_pull_request_means_no_request_and_no_account_means_a_reason() {
    let fixture = fixture(false).await;
    fixture.github.refresh(&fixture.pool).await.unwrap();
    assert!(fixture.mock.calls().is_empty());
    assert_eq!(fixture.github.tracked(), TrackedView::default());

    link(&fixture, &[PR1]).await;
    fixture.github.refresh(&fixture.pool).await.unwrap();
    assert!(fixture.mock.calls().is_empty());
    let view = fixture.github.tracked();
    assert_eq!(view.error.as_deref(), Some(client::SIGNED_OUT));
    assert!(matches!(
        fixture.github.api_or_signed_out().await,
        Err(AppError::Refused {
            code: "github_signed_out",
            ..
        })
    ));
}

#[tokio::test]
async fn the_dialog_reads_the_whole_review_picture() {
    let fixture = fixture(true).await;
    fixture.mock.set(
        1,
        raw(1, "OPEN", Some("FAILURE"), Some("CHANGES_REQUESTED")),
    );
    let api = fixture.github.api().await.unwrap();
    let detail = pulls::detail(&api, &PullRef::parse(PR1).unwrap())
        .await
        .unwrap();
    assert_eq!(
        (
            detail.state.as_str(),
            detail.merged,
            detail.draft,
            detail.mergeable
        ),
        ("open", false, false, Some(true))
    );
    assert_eq!(detail.mergeable_state, "clean");
    assert_eq!((detail.viewer.as_str(), detail.can_review), ("kien", true));
    assert_eq!(detail.body, "Fixes the login bug.");
    assert_eq!(detail.files[0].path, "src/login.rs");
    assert_eq!(detail.files[0].change, "modified");
    assert_eq!(detail.check_runs[0].state, "failing");
    assert_eq!(detail.reviews[0].state, "changes_requested");
    assert_eq!(detail.comments[0].author, "ghost");
    let json = serde_json::to_value(&detail).unwrap();
    assert_eq!(json["status"]["checks"], "failing");
    assert_eq!(json["status"]["review"], "changes_requested");
    assert_eq!(json["mergeableState"], "clean");
    assert!(json["status"].get("nodeId").is_none());

    let mut own = raw(1, "OPEN", None, None);
    own["viewerDidAuthor"] = json!(true);
    fixture.mock.set(1, own);
    let detail = pulls::detail(&api, &PullRef::parse(PR1).unwrap())
        .await
        .unwrap();
    assert!(!detail.can_review, "GitHub does not let an author approve");
}

#[tokio::test]
async fn actions_name_the_reviewed_commit_and_pass_on_githubs_reason() {
    let fixture = fixture(true).await;
    let api = fixture.github.api().await.unwrap();
    let pull = PullRef::parse(PR1).unwrap();

    actions::review(&api, &pull, SHA, actions::ReviewEvent::Approve, None)
        .await
        .unwrap();
    actions::review(
        &api,
        &pull,
        SHA,
        actions::ReviewEvent::RequestChanges,
        Some(" Add a test. "),
    )
    .await
    .unwrap();
    assert!(
        actions::review(&api, &pull, SHA, actions::ReviewEvent::RequestChanges, None)
            .await
            .is_err()
    );
    assert!(
        actions::review(&api, &pull, "abc", actions::ReviewEvent::Approve, None)
            .await
            .is_err()
    );
    actions::comment(&api, &pull, "Looks good").await.unwrap();
    actions::update_branch(&api, &pull, SHA).await.unwrap();
    actions::ready(&api, &pull).await.unwrap();

    let calls: Vec<(String, Value)> = fixture
        .mock
        .calls()
        .into_iter()
        .filter(|(path, _)| path != "/graphql")
        .collect();
    assert_eq!(
        calls,
        [
            (
                "/repos/acme/app/pulls/1/reviews".to_owned(),
                json!({"commit_id": SHA, "event": "APPROVE"})
            ),
            (
                "/repos/acme/app/pulls/1/reviews".to_owned(),
                json!({"commit_id": SHA, "event": "REQUEST_CHANGES", "body": "Add a test."})
            ),
            (
                "/repos/acme/app/issues/1/comments".to_owned(),
                json!({"body": "Looks good"})
            ),
            (
                "/repos/acme/app/pulls/1/update-branch".to_owned(),
                json!({"expected_head_sha": SHA})
            ),
        ]
    );

    let refused = actions::review(
        &api,
        &PullRef::parse(PR2).unwrap(),
        SHA,
        actions::ReviewEvent::Approve,
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(
        plain(&refused),
        "GitHub declined: Unprocessable Entity (Review Can not approve your own pull request)"
    );
}
