//! Project-first Build Space and dual dispatch (`main_coordinator` vs `assigned_bots`) E2E tests.

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{eventually, mock_provider};

#[tokio::test]
async fn project_settings_and_assignments_control_both_dispatch_modes() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("Main synthesized the plan cleanly.".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock.clone()).await;

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");

    let (status, team) = api
        .call(
            Method::POST,
            "/api/spaces/build/bootstrap-team",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{team}");

    let (status, repo) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({
                "path": repo_dir.path().to_str().unwrap(),
                "name": "payments-core",
                "description": "Core billing crate"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let repo_id = repo["id"].as_str().unwrap().to_owned();

    let (status, updated_repo) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/build/repos/{repo_id}"),
            Some(json!({
                "instructions": "Run cargo test -p payments before replying.",
                "defaultDispatchMode": "assigned_bots",
                "defaultExecutionMode": "confirm_plan"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated_repo}");
    assert_eq!(
        updated_repo["instructions"],
        "Run cargo test -p payments before replying."
    );
    assert_eq!(updated_repo["defaultDispatchMode"], "assigned_bots");
    assert_eq!(updated_repo["defaultExecutionMode"], "confirm_plan");

    // Rejects invalid agent assignments ("main" or nonexistent bot).
    let (status, err_main) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/repos/{repo_id}/assignments"),
            Some(json!({
                "assignments": [{ "agentId": "main", "roleLabel": "Boss" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{err_main}");

    let (status, err_unknown) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/repos/{repo_id}/assignments"),
            Some(json!({
                "assignments": [{ "agentId": "ghost-bot", "roleLabel": "Ghost" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{err_unknown}");

    // Assign two auto_read bots and one manual-only reviewer bot.
    let (status, assigned) = api
        .call(
            Method::PUT,
            &format!("/api/spaces/build/repos/{repo_id}/assignments"),
            Some(json!({
                "assignments": [
                    {
                        "agentId": "build-architect",
                        "roleLabel": "API Architect",
                        "responsibilities": "Verify route & DB contracts",
                        "fileScope": "crates/server/**",
                        "autoRead": true,
                        "priority": 0
                    },
                    {
                        "agentId": "build-engineer",
                        "roleLabel": "UI Engineer",
                        "responsibilities": "Update web components",
                        "fileScope": "web/src/**",
                        "autoRead": true,
                        "priority": 1
                    },
                    {
                        "agentId": "build-reviewer",
                        "roleLabel": "Manual Reviewer",
                        "responsibilities": "Final manual sign-off",
                        "fileScope": "**",
                        "autoRead": false,
                        "priority": 2
                    }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{assigned}");
    assert_eq!(assigned["items"].as_array().unwrap().len(), 3);

    // Session created under the project inherits project defaults.
    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({
                "title": "Invoice webhook retry",
                "repoId": repo_id
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["mode"], "confirm_plan");
    assert_eq!(session["dispatchMode"], "assigned_bots");
    assert_eq!(session["projectName"], "payments-core");
    let session_id = session["id"].as_str().unwrap().to_owned();
    let conversation_id = session["conversationId"].as_str().unwrap().to_owned();

    // Filter sessions by project id & confirm project sessionCount == 1.
    let by_proj = api
        .get(&format!("/api/spaces/build/sessions?repoId={repo_id}"))
        .await;
    assert_eq!(by_proj["items"].as_array().unwrap().len(), 1);
    let repos_list = api.get("/api/spaces/build/repos").await;
    assert_eq!(repos_list["items"][0]["sessionCount"], 1);
    assert_eq!(repos_list["items"][0]["assignments"].as_array().unwrap().len(), 3);

    // Send prompt in assigned_bots mode -> direct fan-out ONLY to the 2 auto_read bots.
    let (status, sent) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({
                "message": "Inspect invoice retry idempotency across backend and UI."
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["effectiveDispatchMode"], "assigned_bots");
    assert!(sent["run"].is_null(), "{sent}");
    let dispatched = sent["dispatched"].as_array().unwrap();
    assert_eq!(dispatched.len(), 2, "{sent}");
    assert_eq!(dispatched[0]["agentId"], "build-architect");
    assert_eq!(dispatched[1]["agentId"], "build-engineer");

    let detail = api
        .get(&format!("/api/spaces/build/sessions/{session_id}"))
        .await;
    assert_eq!(detail["project"]["id"], repo_id);
    assert_eq!(detail["tasks"].as_array().unwrap().len(), 2);
    let team_msgs = detail["teamMessages"].as_array().unwrap();
    assert_eq!(team_msgs.len(), 2);
    for msg in team_msgs {
        assert_eq!(msg["from_agent"], "main");
        assert_eq!(msg["mission_id"], session["missionId"]);
        assert!(
            msg["content"]
                .as_str()
                .unwrap()
                .contains("Run cargo test -p payments before replying."),
            "{msg}"
        );
        assert!(
            msg["content"]
                .as_str()
                .unwrap()
                .contains("Inspect invoice retry idempotency across backend and UI."),
            "{msg}"
        );
    }

    let conv = api
        .get(&format!("/api/conversations/{conversation_id}/updates"))
        .await;
    let conv_msgs = conv["messages"].as_array().unwrap();
    assert!(
        conv_msgs
            .iter()
            .any(|m| m["message"]["role"] == "user"
                && m["message"]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Inspect invoice retry idempotency")),
        "{conv}"
    );

    // Switch session to main_coordinator -> runs Main with project instructions & roster in prompt.
    let (status, sent_main) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({
                "dispatchMode": "main_coordinator",
                "message": "Coordinate the final implementation plan."
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent_main}");
    assert_eq!(sent_main["effectiveDispatchMode"], "main_coordinator");
    assert!(sent_main["dispatched"].as_array().unwrap().is_empty());
    let run_id = sent_main["run"]["id"].as_str().unwrap().to_owned();

    let finished = eventually(
        || async { api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");

    let llm_req = mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .find(|body| {
            body["messages"].as_array().is_some_and(|msgs| {
                msgs.iter().any(|m| {
                    m["content"]
                        .as_str()
                        .is_some_and(|c| c.contains("Coordinate the final implementation plan."))
                })
            })
        })
        .cloned()
        .expect("LLM request for main_coordinator turn");
    let joined_messages: String = llm_req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        joined_messages.contains("Run cargo test -p payments before replying."),
        "{joined_messages}"
    );
    assert!(
        joined_messages.contains("build-architect (API Architect)"),
        "{joined_messages}"
    );
}

#[tokio::test]
async fn assigned_bots_mode_falls_back_to_main_when_no_auto_read_bots_assigned() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let mock = mock_provider::Mock::new("Fallback handled by Main.".to_owned());
    let (api, _state) = mock_provider::setup_with_state(home.path(), mock.clone()).await;

    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, repo) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({
                "path": repo_dir.path().to_str().unwrap(),
                "name": "empty-roster-proj",
                "defaultDispatchMode": "assigned_bots"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");

    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({
                "title": "Solo triage",
                "repoId": repo["id"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["dispatchMode"], "assigned_bots");

    let (status, sent) = api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{}/messages", session["id"].as_str().unwrap()),
            Some(json!({
                "message": "Check why CI is red."
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["effectiveDispatchMode"], "main_coordinator");
    assert_eq!(sent["fallbackReason"], "no_assigned_bots");
    assert!(sent["dispatched"].as_array().unwrap().is_empty());
    let run_id = sent["run"]["id"].as_str().unwrap().to_owned();

    let finished = eventually(
        || async { api.get(&format!("/api/runs/{run_id}")).await },
        |run: &Value| {
            run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed"
        },
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");
}
