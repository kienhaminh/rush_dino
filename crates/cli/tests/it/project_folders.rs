//! Project folders through the catalog: the real `rushdino` CLI and the agent
//! `command` tool driven by a recorded LLM link, list and unlink folders.
//! Production server, real migrations and HMAC auth.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/project_folders/`.
//!
//! Failure modes this guards:
//! - an agent's `catalog.list` shows no project command, so it cannot find a
//!   way to link a folder;
//! - a link is reported but not persisted, or a second link of the same
//!   path creates a duplicate;
//! - a relative, missing or file path is linked;
//! - unlinking deletes the folder's files, or leaves them in the Library;
//! - a run bound to one project reads another, or widens its own project's
//!   folders through its task grant;
//! - the shell form of unlink runs without the user's OK.
use crate::support;

use std::sync::{Arc, Mutex};

use axum::{extract::State, routing::post, Json, Router};
use serde_json::{json, Value};
use support::{
    assert_error, cli, free_port, head_commit, serve, start_server, write_evidence, write_home,
    Evidence, Http,
};

const SECRET: &str = "canary-operator-secret-project-folders-3c9e";

type Requests = Arc<Mutex<Vec<Value>>>;

/// Recorded LLM: each user message is the `command` tool's arguments.
async fn recorded_llm(State(requests): State<Requests>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let chunk = if last["role"] == "tool" {
        json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0,
            "id": format!("call_{}", messages.len()),
            "type": "function",
            "function": {"name": "command", "arguments": last["content"].as_str().unwrap_or("{}")},
        }]}, "finish_reason": "tool_calls"}]})
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Runs one assistant run whose only tool call is `command` with `args`.
async fn agent_call(http: &Http, requests: &Requests, run: Value, args: Value) -> Value {
    let before = requests.lock().unwrap().len();
    let mut body = run;
    body["message"] = json!(args.to_string());
    let (status, run) = http.post("/api/runs", &body).await;
    assert!(status == 200 || status == 202, "{run}");
    let run_id = run["id"].as_str().expect("run id").to_owned();
    let (status, waited) = http
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(status, 200, "{waited}");
    let requests = requests.lock().unwrap();
    let messages = requests[before..].last().expect("follow-up llm request")["messages"].clone();
    let content = messages
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_else(|| panic!("no tool result in {messages}"))
        .to_owned();
    serde_json::from_str(&content)
        .unwrap_or_else(|_| panic!("tool result is an envelope: {content}"))
}

fn command(id: &str, arguments: Value) -> Value {
    json!({"commandId": id, "contractVersion": 1, "arguments": arguments})
}

fn paths(listing: &Value) -> Vec<String> {
    let items = if listing["data"].is_object() {
        &listing["data"]["items"]
    } else {
        &listing["items"]
    };
    items
        .as_array()
        .unwrap_or_else(|| panic!("items in {listing}"))
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .collect()
}

async fn create_project(http: &Http, name: &str) -> String {
    let (status, project) = http.post("/api/projects", &json!({"name": name})).await;
    assert!(status == 200 || status == 201, "{project}");
    project["id"].as_str().expect("project id").to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_link_and_unlink_through_the_catalog_from_cli_and_agent() {
    let mut evidence = Evidence::default();
    let requests: Requests = Arc::default();
    let llm = serve(
        Router::new()
            .route("/v1/chat/completions", post(recorded_llm))
            .with_state(requests.clone()),
    )
    .await;
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let folders = tempfile::tempdir().expect("folders");
    let site = folders.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("README.md"), "# Site\nlaunch checklist\n").unwrap();
    let docs = folders.path().join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let site_path = site.display().to_string();
    let docs_path = docs.display().to_string();

    let port = free_port();
    let config = write_home(home, port, true, SECRET, Some(&llm));
    let _server = start_server(home, config).await;
    let http = Http::new(port, Some(SECRET));
    let website = create_project(&http, "Website").await;
    let other = create_project(&http, "Other").await;
    let (_, conversation) = http
        .post("/api/conversations", &json!({"title": "project folders"}))
        .await;
    let main = json!({"conversationId": conversation["id"]});

    // P01: the discovery that failed before finds the folder commands.
    let scopes = agent_call(
        &http,
        &requests,
        main.clone(),
        command("catalog.list", json!({})),
    )
    .await;
    evidence.record("P01.scopes", "tool", scopes.clone());
    let project_scope = scopes["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "project")
        .unwrap_or_else(|| panic!("project scope in {scopes}"));
    assert_eq!(project_scope["availability"], "available", "{scopes}");
    let listed = agent_call(
        &http,
        &requests,
        main.clone(),
        command("catalog.list", json!({"scope": "project"})),
    )
    .await;
    evidence.record("P01.commands", "tool", listed.clone());
    let ids = support::ids(&listed["data"]["items"]);
    for id in [
        "project.list",
        "project.get",
        "project.folder.list",
        "project.folder.link",
        "project.folder.unlink",
    ] {
        assert!(ids.iter().any(|i| i == id), "{id} in {listed}");
    }
    let described = agent_call(
        &http,
        &requests,
        main.clone(),
        command(
            "catalog.describe",
            json!({"commandId": "project.folder.link"}),
        ),
    )
    .await;
    evidence.record("P01.describe", "tool", described.clone());
    assert_eq!(described["status"], "succeeded", "{described}");

    // P02: the agent finds the project and links a folder.
    let projects = agent_call(
        &http,
        &requests,
        main.clone(),
        command("project.list", json!({})),
    )
    .await;
    evidence.record("P02.list", "tool", projects.clone());
    let found: Vec<&Value> = projects["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    assert!(
        found
            .iter()
            .any(|p| p["projectId"] == website.as_str() && p["name"] == "Website"),
        "{projects}"
    );
    let linked = agent_call(
        &http,
        &requests,
        main.clone(),
        command(
            "project.folder.link",
            json!({"projectId": website, "path": site_path}),
        ),
    )
    .await;
    evidence.record("P02.link", "tool", linked.clone());
    assert_eq!(linked["status"], "succeeded", "{linked}");
    assert_eq!(linked["data"]["created"], true, "{linked}");
    let site_folder = linked["data"]["folder"]["folderId"]
        .as_str()
        .unwrap()
        .to_owned();
    let (_, http_folders) = http.get(&format!("/api/projects/{website}/folders")).await;
    assert_eq!(paths(&http_folders), [site_path.as_str()], "{http_folders}");

    // P03: the CLI sees the same link; relinking returns it unchanged.
    let args = [
        "project",
        "folder",
        "list",
        "--project-id",
        &website,
        "--json",
    ];
    let listed = cli(home, &args).await;
    evidence.cli("P03.list", &args, &listed);
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    assert_eq!(paths(&listed.envelope()), [site_path.as_str()]);
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        &website,
        "--path",
        &site_path,
        "--json",
    ];
    let again = cli(home, &args).await;
    evidence.cli("P03.relink", &args, &again);
    assert_eq!(again.code, 0, "{}", again.stderr);
    assert_eq!(again.envelope()["data"]["created"], false);
    assert_eq!(again.envelope()["data"]["folder"]["folderId"], site_folder);
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        &website,
        "--path",
        &docs_path,
        "--name",
        "Docs",
    ];
    let docs_link = cli(home, &args).await;
    evidence.cli("P03.link", &args, &docs_link);
    assert_eq!(docs_link.code, 0, "{}", docs_link.stderr);
    assert_eq!(docs_link.envelope()["data"]["folder"]["name"], "Docs");

    // P04: only an absolute path to an existing folder is linked.
    let file_path = site.join("README.md").display().to_string();
    let missing = folders.path().join("missing").display().to_string();
    for (case, path) in [
        ("relative", "site"),
        ("missing", missing.as_str()),
        ("file", file_path.as_str()),
    ] {
        let args = [
            "project",
            "folder",
            "link",
            "--project-id",
            &website,
            "--path",
            path,
        ];
        let refused = cli(home, &args).await;
        evidence.cli(&format!("P04.{case}"), &args, &refused);
        assert_eq!(refused.code, 2, "{case}: {}", refused.stdout);
        assert_error(&refused.envelope(), "invalid_arguments");
    }
    let args = [
        "project",
        "folder",
        "link",
        "--project-id",
        "proj_nope",
        "--path",
        &docs_path,
    ];
    let unknown = cli(home, &args).await;
    evidence.cli("P04.unknown_project", &args, &unknown);
    assert_error(&unknown.envelope(), "not_found");

    // P05: a run bound to a project neither reads another project nor
    // changes its own folders.
    let bound = json!({"conversationId": "desktop", "projectId": other});
    let foreign = agent_call(
        &http,
        &requests,
        bound.clone(),
        command("project.folder.list", json!({"projectId": website})),
    )
    .await;
    evidence.record("P05.foreign_read", "tool", foreign.clone());
    assert_error(&foreign, "project_mismatch");
    let own = agent_call(
        &http,
        &requests,
        bound.clone(),
        command("project.folder.list", json!({"projectId": other})),
    )
    .await;
    evidence.record("P05.own_read", "tool", own.clone());
    assert_eq!(own["status"], "succeeded", "{own}");
    let seen = agent_call(
        &http,
        &requests,
        bound.clone(),
        command("project.list", json!({})),
    )
    .await;
    evidence.record("P05.list", "tool", seen.clone());
    assert_eq!(
        seen["data"]["items"].as_array().map(Vec::len),
        Some(1),
        "{seen}"
    );
    assert_eq!(
        seen["data"]["items"][0]["projectId"],
        other.as_str(),
        "{seen}"
    );
    let widen = agent_call(
        &http,
        &requests,
        bound,
        command(
            "project.folder.link",
            json!({"projectId": other, "path": docs_path}),
        ),
    )
    .await;
    evidence.record("P05.widen", "tool", widen.clone());
    assert_error(&widen, "unknown_command");
    let (_, other_folders) = http.get(&format!("/api/projects/{other}/folders")).await;
    assert!(paths(&other_folders).is_empty(), "{other_folders}");

    // P06: unlinking keeps the files on disk and drops them from the Library.
    let indexed: i64 = library_rows(home, &website, &site_folder).await;
    evidence.record("P06.indexed", "db", json!({"libraryFiles": indexed}));
    assert!(indexed > 0, "the linked folder was not indexed");
    let unlinked = agent_call(
        &http,
        &requests,
        main.clone(),
        command(
            "project.folder.unlink",
            json!({"projectId": website, "path": site_path}),
        ),
    )
    .await;
    evidence.record("P06.unlink", "tool", unlinked.clone());
    assert_eq!(unlinked["status"], "succeeded", "{unlinked}");
    assert_eq!(unlinked["data"]["keptOnDisk"], true);
    assert!(site.join("README.md").exists(), "unlink deleted files");
    assert_eq!(library_rows(home, &website, &site_folder).await, 0);
    let args = [
        "project",
        "folder",
        "unlink",
        "--project-id",
        &website,
        "--folder-id",
        &site_folder,
    ];
    let twice = cli(home, &args).await;
    evidence.cli("P06.unlink_twice", &args, &twice);
    assert_error(&twice.envelope(), "not_found");
    let args = ["project", "get", "--project-id", &website, "--json"];
    let got = cli(home, &args).await;
    evidence.cli("P06.get", &args, &got);
    let got = got.envelope();
    let remaining: Vec<&str> = got["data"]["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(remaining, [docs_path.as_str()]);

    // P07: the shell form of unlink waits for the user.
    let shell = format!("rushdino project folder unlink --project-id {website} --path {docs_path}");
    let reason = rushdino_security::shell_danger::dangerous(&shell);
    evidence.record(
        "P07.shell",
        "detector",
        json!({"command": shell, "reason": reason}),
    );
    assert_eq!(reason, Some("unlinks a Project folder"));

    let dir = write_evidence(
        "project_folders",
        &json!({"test": "project_folders", "commit": head_commit()}),
        &evidence.events,
        "cargo test -p rushdino-cli --test it project_folders::\n",
        &[],
    );
    eprintln!("evidence: {}", dir.display());
}

async fn library_rows(home: &std::path::Path, project: &str, root: &str) -> i64 {
    let url = format!("sqlite://{}?mode=ro", home.join("data.db").display());
    let pool = sqlx::SqlitePool::connect(&url).await.expect("open db");
    let count =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_files WHERE project_id = ? AND root = ?")
            .bind(project)
            .bind(root)
            .fetch_one(&pool)
            .await
            .expect("count library rows");
    pool.close().await;
    count
}
