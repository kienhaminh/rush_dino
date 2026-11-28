//! Main-led Build Session turns.

use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::support::{eventually, mock_provider};

#[tokio::test]
async fn project_messages_start_main_with_the_session_context() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("I reviewed the invoice flow.".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock.clone()).await;

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");

    // Folder browser lists child directories on the machine and flags git repos.
    std::fs::create_dir_all(repo_dir.path().join("child-git/.git")).unwrap();
    let encoded_root = url::form_urlencoded::byte_serialize(
        repo_dir.path().to_string_lossy().as_bytes(),
    )
    .collect::<String>();
    let listing = api
        .get(&format!("/api/spaces/build/folders?path={encoded_root}"))
        .await;
    assert_eq!(
        listing["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "child-git")
            .and_then(|entry| entry["isGitRepo"].as_bool()),
        Some(true)
    );

    let (status, repo) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": repo_dir.path(), "name": "payments-core" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let repo_id = repo["id"].as_str().unwrap();

    // Only a GitHub repository URL is cloned; anything else is refused before git runs.
    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "url": "https://gitlab.com/acme/app", "cloneInto": repo_dir.path().join("clone") })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(!repo_dir.path().join("clone").exists());

    let (status, renamed) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/build/repos/{repo_id}"),
            Some(json!({ "name": "payments" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "payments");

    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Invoice retries", "repoId": repo_id })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let session_id = session["id"].as_str().unwrap();
    let by_project = api
        .get(&format!("/api/spaces/build/sessions?repoId={repo_id}"))
        .await;
    assert_eq!(by_project["items"][0]["id"], session_id);
    let projects = api.get("/api/spaces/build/repos").await;
    assert_eq!(projects["items"][0]["sessionCount"], 1);
    let message = "Review the invoice retry flow.";
    let (status, sent) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({ "message": message })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["session"]["status"], "analyzing");
    let run_id = sent["run"]["id"].as_str().unwrap();
    let finished = eventually(
        || async { api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");

    let expected = format!(
        "[Build Session: {session_id} | Project: payments | Repo: {} | Branch: main | Mission: {} | Board label: build:{session_id}]\n\n{message}",
        repo_dir.path().canonicalize().unwrap().display(),
        session["missionId"].as_str().unwrap(),
    );
    assert!(
        mock.requests.lock().unwrap().iter().any(|body| {
            body["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|entry| {
                    entry["role"] == "user"
                        && entry["content"]
                            .as_str()
                            .is_some_and(|text| text.contains(&expected))
                })
            })
        }),
        "Main's provider request should contain the Build Session header and operator message"
    );
}
