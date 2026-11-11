use crate::support;

use std::path::Path;

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
    routing::post,
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    async fn reply(Json(body): Json<Value>) -> String {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("mock:{}", body["model"])}, "finish_reason": "stop"}]});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }
    let upstream = crate::support::signed::serve(
        Router::new().merge(crate::support::responses_mock::routes(post(reply))),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create test home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{upstream}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("main-openai", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    support::build_test_app(home, config, credentials).await
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let payload = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (
        status,
        serde_json::from_slice(&payload).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn project_folder_admission_rejects_unavailable_paths_without_mutation() {
    let dir = tempfile::tempdir().expect("home");
    let app = create_test_app(dir.path()).await;
    let workspace = dir.path().join("workspace");
    std::fs::create_dir(&workspace).expect("workspace");
    let file = dir.path().join("file.txt");
    std::fs::write(&file, "not a directory").expect("file");
    let invalid = [
        dir.path().join("missing").to_string_lossy().into_owned(),
        file.to_string_lossy().into_owned(),
        "relative/folder".to_owned(),
    ];
    for path in &invalid {
        let (status, _) = send_json(
            &app,
            Method::POST,
            "/api/projects",
            json!({"name":"Invalid", "path":path}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "create accepted {path}");
    }
    let (_, list) = send_json(&app, Method::GET, "/api/projects", Value::Null).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name":"Original", "path":workspace}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["id"].as_str().unwrap();
    for path in &invalid {
        let (status, _) = send_json(
            &app,
            Method::PATCH,
            &format!("/api/projects/{id}"),
            json!({"name":"Must not persist", "path":path}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "update accepted {path}");
        let (status, _) = send_json(
            &app,
            Method::POST,
            &format!("/api/projects/{id}/folders"),
            json!({"path":path}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "folder accepted {path}");
    }
    let (_, detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(detail["project"]["name"], "Original");
    assert_eq!(detail["project"]["path"], workspace.to_str().unwrap());
    assert_eq!(detail["project"]["folders"].as_array().unwrap().len(), 1);
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name":"No folder"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "folder remains optional");
}

#[tokio::test]
async fn test_project_lifecycle_and_plan_management_e2e() {
    let dir = tempfile::tempdir().expect("create temp dir");
    let app = create_test_app(dir.path()).await;

    let mobile = dir.path().join("mobile");
    let source = dir.path().join("src");
    let documentation = dir.path().join("documentation");
    for folder in [&mobile, &source, &documentation] {
        std::fs::create_dir(folder).expect("create project folder");
    }

    // 1. Initially projects list is empty
    let (status, body) = send_json(&app, Method::GET, "/api/projects", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().map(|a| a.len()), Some(0));

    // 2. Reject project creation with empty name
    let (status, err) = send_json(
        &app,
        Method::POST,
        "/api/projects",
        json!({ "name": "   ", "description": "Invalid" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err["error"].as_str().unwrap_or("").contains("name"));

    // 3. Create a valid project
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/projects",
        json!({
            "name": "RushDino Mobile",
            "description": "Native iOS/macOS client",
            "path": mobile.to_str().unwrap()
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let project_id = created["id"].as_str().expect("project id must be string");
    assert!(project_id.starts_with("proj_"));
    assert_eq!(created["name"], "RushDino Mobile");
    assert_eq!(created["description"], "Native iOS/macOS client");
    assert_eq!(created["path"], mobile.to_str().unwrap());
    assert_eq!(created["workflowCount"], 0);

    // 4. List projects shows the newly created project
    let (status, list) = send_json(&app, Method::GET, "/api/projects", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let items = list["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], project_id);
    assert_eq!(items[0]["name"], "RushDino Mobile");

    // 5. Get project detail
    let (status, detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["project"]["id"], project_id);
    assert_eq!(detail["workflows"].as_array().map(|a| a.len()), Some(0));

    // 6. Update project
    let (status, updated) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/projects/{project_id}"),
        json!({
            "name": "RushDino Desktop & Mobile",
            "description": "Cross-platform clients"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["name"], "RushDino Desktop & Mobile");
    assert_eq!(updated["description"], "Cross-platform clients");
    assert_eq!(updated["path"], mobile.to_str().unwrap());

    // 7. Test linking a workflow
    // First, link nonexistent workflow fails with 404
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/workflows"),
        json!({ "workflowId": "nonexistent_work_id" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Insert a dummy workflow directly into DB to test linking
    let db_path = dir.path().join("data.db");
    let pool = rushdino_common::db::init_pool(&db_path)
        .await
        .expect("pool");
    let workflow_id = "work_test_12345";
    let rev_id = "rev_test_12345";
    sqlx::query(
        "INSERT INTO works (
            work_id, owner_id, command_id, request, objective, criteria_json,
            conversation_id, admission_json, budget_limits_json, deadline_at,
            state, reason, work_version, event_cursor, revision_id, created_at, updated_at
        ) VALUES (
            ?, 'operator', 'cmd_1', 'request', 'Build release candidate', '[]',
            'desktop', '{}', '{}', '2026-09-26T01:00:00Z',
            'executing', 'running', 1, 1, ?,
            '2026-09-26T00:00:00Z', '2026-09-26T00:00:00Z'
        )",
    )
    .bind(workflow_id)
    .bind(rev_id)
    .execute(&pool)
    .await
    .expect("insert work");

    sqlx::query(
        "INSERT INTO workflow_revisions (revision_id, owner_id, work_id, ordinal, graph_json, graph_digest, created_at)
         VALUES (?, 'operator', ?, 1, ?, 'digest_1', '2026-09-26T00:00:00Z')",
    )
    .bind(rev_id)
    .bind(workflow_id)
    .bind(
        json!({
            "schemaVersion": 1,
            "objective": "Build release candidate",
            "criteria": ["Compile binaries", "Pass all tests"],
            "nodes": [],
            "maxConcurrency": 2
        })
        .to_string(),
    )
    .execute(&pool)
    .await
    .expect("insert revision");

    // Now link this workflow to project
    let (status, link_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/workflows"),
        json!({ "workflowId": workflow_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link_res["ok"], true);

    // Linking again is idempotent
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/workflows"),
        json!({ "workflowId": workflow_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // List project workflows
    let (status, project_workflows) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}/workflows"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pw_items = project_workflows["items"].as_array().expect("items array");
    assert_eq!(pw_items.len(), 1);
    assert_eq!(pw_items[0]["workflowId"], workflow_id);
    assert_eq!(pw_items[0]["objective"], "Build release candidate");

    // Project summary shows updated workflowCount = 1
    let (status, list) = send_json(&app, Method::GET, "/api/projects", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"][0]["workflowCount"], 1);

    // 8. Unlink workflow
    let (status, unlink_res) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/projects/{project_id}/workflows/{workflow_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unlink_res["ok"], true);

    // Project workflows list is now empty
    let (status, project_workflows) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}/workflows"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        project_workflows["items"].as_array().map(|a| a.len()),
        Some(0)
    );

    // But the workflow itself still exists in works
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE work_id=?)")
        .bind(workflow_id)
        .fetch_one(&pool)
        .await
        .expect("query scalar");
    assert!(
        exists,
        "underlying workflow must not be deleted when unlinking"
    );

    // 9. Folder management for project
    // 9a. Reject empty folder path
    let (status, err) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/folders"),
        json!({ "path": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err["error"].as_str().unwrap_or("").contains("path"));

    // 9b. Add folder with explicit name
    let (status, folder1) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/folders"),
        json!({
            "path": source.to_str().unwrap(),
            "name": "Source Code"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(folder1["path"], source.to_str().unwrap());
    assert_eq!(folder1["name"], "Source Code");
    let folder1_id = folder1["id"].as_str().expect("folder id");

    // 9c. Add folder without name (defaults to directory basename)
    let (status, folder2) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/folders"),
        json!({
            "path": documentation.to_str().unwrap()
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(folder2["path"], documentation.to_str().unwrap());
    assert_eq!(folder2["name"], "documentation");

    // 9d. Adding duplicate folder returns existing folder (idempotent)
    let (status, dup) = send_json(
        &app,
        Method::POST,
        &format!("/api/projects/{project_id}/folders"),
        json!({
            "path": source.to_str().unwrap()
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dup["id"], folder1["id"]);

    // 9e. List project folders
    let (status, folders_list) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}/folders"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(folders_list["items"].as_array().map(|a| a.len()), Some(3));

    // 9f. Project detail includes folders
    let (status, detail_with_folders) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        detail_with_folders["project"]["folders"]
            .as_array()
            .map(|a| a.len()),
        Some(3)
    );

    // 9g. Remove folder
    let (status, del_f_res) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/projects/{project_id}/folders/{folder1_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(del_f_res["ok"], true);

    let (status, folders_after) = send_json(
        &app,
        Method::GET,
        &format!("/api/projects/{project_id}/folders"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(folders_after["items"].as_array().map(|a| a.len()), Some(2));
    assert!(source.exists(), "removing a folder left it on disk");

    // 10. Delete project
    let (status, del_res) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/projects/{project_id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(del_res["ok"], true);
    assert!(
        source.exists(),
        "deleting a Project left its folders on disk"
    );

    // List is now empty
    let (status, list) = send_json(&app, Method::GET, "/api/projects", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().map(|a| a.len()), Some(0));
}
