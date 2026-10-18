use crate::support;

use std::{path::Path, process::Command};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

const SPEC: &str = r#"version = 1

[setup]
run = ["echo built > built.txt"]

[[services]]
name = "web"
run = "exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;

async fn app(home: &Path) -> (axum::Router, rushdino_server::AppState) {
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "llama3.2".to_owned(),
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![profile];
    support::build_test_app_with_state(home, config, CredentialsConfig::default()).await
}

async fn send(app: &axum::Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

/// A repository with `hello.txt` and, when given, a committed environment declaration.
fn repository(dir: &Path, spec: Option<&str>) {
    std::fs::create_dir_all(dir).expect("repo dir");
    git(dir, &["init", "--quiet", "-b", "main"]);
    std::fs::write(dir.join("hello.txt"), "hello from main\n").expect("hello");
    if let Some(spec) = spec {
        std::fs::create_dir_all(dir.join(".rushdino")).expect("spec dir");
        std::fs::write(dir.join(".rushdino/environment.toml"), spec).expect("spec");
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "--quiet", "-m", "init"]);
}

async fn project(app: &axum::Router, name: &str, path: &Path) -> String {
    let (status, body) = send(
        app,
        Method::POST,
        "/api/projects",
        json!({ "name": name, "path": path }),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    body["id"].as_str().expect("project id").to_owned()
}

async fn through_proxy(proxy: u16, host: &str, path: &str) -> Option<(u16, String)> {
    let response = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{proxy}{path}"))
        .header("host", host)
        .send()
        .await
        .ok()?;
    let status = response.status().as_u16();
    Some((status, response.text().await.unwrap_or_default()))
}

#[tokio::test]
async fn environment_serves_its_worktree_through_the_proxy_until_removed() {
    let home = tempfile::tempdir().expect("home");
    let (app, state) = app(home.path()).await;
    let repo = home.path().join("work/shop");
    repository(&repo, Some(SPEC));
    let project_id = project(&app, "Shop Front", &repo).await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("proxy");
    let proxy = listener.local_addr().expect("addr").port();
    state.environments.set_proxy_port(proxy);
    let proxy_task = tokio::spawn(rushdino_server::environments::proxy::serve(
        listener,
        state.environments.clone(),
    ));

    let (status, first) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["state"], "ready");
    let id = first["id"].as_str().expect("id").to_owned();
    let worktree = repo.join(".rushdino/worktrees").join(&id);
    assert_eq!(
        Path::new(first["worktree"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        worktree.canonicalize().unwrap()
    );
    assert_eq!(first["branch"], format!("rushdino/shop-front-{id}"));
    assert_eq!(
        first["url"],
        format!("http://{id}.shop-front.localhost:{proxy}/")
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("built.txt")).unwrap(),
        "built\n",
        "setup ran in the worktree"
    );
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert!(exclude.contains("/.rushdino/worktrees/"));
    let status = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(status.stdout.is_empty(), "worktrees stay out of git status");

    // The prototype runs independently of the user's checkout.
    std::fs::write(repo.join("hello.txt"), "edited by the user\n").unwrap();
    std::fs::write(worktree.join("hello.txt"), "hello from the environment\n").unwrap();

    let (second_status, second) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(second_status, StatusCode::OK, "{second}");
    let second_id = second["id"].as_str().unwrap().to_owned();
    assert_ne!(
        first["services"][0]["port"], second["services"][0]["port"],
        "each environment gets its own port"
    );

    let host = format!("{id}.shop-front.localhost:{proxy}");
    assert_eq!(
        through_proxy(proxy, &host, "/hello.txt").await,
        Some((200, "hello from the environment\n".to_owned()))
    );
    assert_eq!(
        through_proxy(
            proxy,
            &format!("{second_id}.shop-front.localhost"),
            "/hello.txt"
        )
        .await,
        Some((200, "hello from main\n".to_owned()))
    );
    let unknown = through_proxy(proxy, "nothere.shop-front.localhost", "/").await;
    assert_eq!(unknown.map(|(status, _)| status), Some(404));

    let (_, logs) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}/logs?lines=50"),
        Value::Null,
    )
    .await;
    assert!(
        logs["text"]
            .as_str()
            .unwrap_or_default()
            .contains("hello.txt"),
        "service log records requests: {logs}"
    );

    let (_, stopped) = send(
        &app,
        Method::POST,
        &format!("/api/environments/{id}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["url"], Value::Null);
    let port = first["services"][0]["port"].as_u64().unwrap() as u16;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err(),
        "stopping kills the service"
    );
    assert_eq!(
        through_proxy(proxy, &host, "/")
            .await
            .map(|(status, _)| status),
        Some(404)
    );

    let (_, restarted) = send(
        &app,
        Method::POST,
        &format!("/api/environments/{id}/start"),
        Value::Null,
    )
    .await;
    assert_eq!(restarted["state"], "ready", "{restarted}");
    assert_eq!(
        through_proxy(proxy, &host, "/hello.txt").await,
        Some((200, "hello from the environment\n".to_owned()))
    );

    for env in [&id, &second_id] {
        let (status, removed) = send(
            &app,
            Method::DELETE,
            &format!("/api/environments/{env}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{removed}");
    }
    assert!(!worktree.exists(), "worktree removed");
    let list = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["worktree", "list"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&list.stdout).contains(&id));
    let branches = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["branch", "--list", "rushdino/*"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&branches.stdout).contains(&id),
        "the branch outlives the environment"
    );
    let (_, list) = send(&app, Method::GET, "/api/environments", Value::Null).await;
    assert_eq!(list["items"], json!([]));
    assert!(through_proxy(proxy, &host, "/")
        .await
        .is_some_and(|(s, _)| s == 404));

    proxy_task.abort();
    support::server::write_artifact(
        "environments_e2e.json",
        &json!({ "first": first, "second": second, "stopped": stopped, "logs": logs }),
    );
}

#[tokio::test]
async fn unsupported_declarations_and_folders_are_refused_before_any_worktree() {
    let home = tempfile::tempdir().expect("home");
    let (app, _state) = app(home.path()).await;

    let data = home.path().join("work/data");
    repository(
        &data,
        Some("version = 1\n[[services]]\nname = \"web\"\nrun = \"x\"\n[data]\nstrategy = \"sqlite-copy\"\n"),
    );
    let missing = home.path().join("work/missing");
    repository(&missing, None);
    let plain = home.path().join("work/plain");
    std::fs::create_dir_all(&plain).unwrap();

    for (name, folder, expected) in [
        ("Data", &data, "[data]"),
        ("Missing", &missing, "is not committed"),
        ("Plain", &plain, "not a Git repository"),
    ] {
        let project_id = project(&app, name, folder).await;
        let (status, body) = send(
            &app,
            Method::POST,
            "/api/environments",
            json!({ "project_id": project_id }),
        )
        .await;
        assert!(status.is_client_error(), "{name}: {status} {body}");
        assert!(body.to_string().contains(expected), "{name}: {body}");
        assert!(!folder.join(".rushdino/worktrees").exists(), "{name}");
    }
    let (_, list) = send(&app, Method::GET, "/api/environments", Value::Null).await;
    assert_eq!(list["items"], json!([]));
}

#[tokio::test]
async fn environments_stay_readable_during_setup_and_reload_as_stopped() {
    let home = tempfile::tempdir().expect("home");
    let (app, state) = app(home.path()).await;
    let repo = home.path().join("work/slow");
    repository(
        &repo,
        Some(&SPEC.replace("echo built > built.txt", "sleep 3")),
    );
    let project_id = project(&app, "Slow", &repo).await;

    let creating = {
        let app = app.clone();
        tokio::spawn(async move {
            send(
                &app,
                Method::POST,
                "/api/environments",
                json!({ "project_id": project_id }),
            )
            .await
        })
    };
    let listed = support::server::wait_until("provisioning environment listed", || {
        let app = app.clone();
        async move {
            let started = std::time::Instant::now();
            let (_, list) = send(&app, Method::GET, "/api/environments", Value::Null).await;
            assert!(
                started.elapsed() < std::time::Duration::from_secs(1),
                "list waits for setup"
            );
            (list["items"].as_array().map_or(0, Vec::len) == 1).then_some(list)
        }
    })
    .await;
    assert_eq!(listed["items"][0]["state"], "provisioning");
    let id = listed["items"][0]["id"].as_str().unwrap().to_owned();
    let (_, single) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(single["state"], "provisioning");

    let (status, created) = creating.await.expect("create task");
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["state"], "ready");

    let reloaded = rushdino_server::environments::EnvironmentService::new(
        &state.config().data_dir,
        state.pool(),
    );
    let record = reloaded.get(&id).await.expect("manifest reloads");
    assert_eq!(
        serde_json::to_value(record.state).unwrap(),
        "stopped",
        "services do not survive a restart"
    );

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}
