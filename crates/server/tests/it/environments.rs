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
    let supervisor = std::env::current_exe()
        .expect("test executable")
        .parent()
        .and_then(Path::parent)
        .expect("target directory")
        .join("rushdino-supervisor");
    assert!(
        supervisor.is_file(),
        "build the rushdino-supervisor helper before this test: {}",
        supervisor.display()
    );
    config.commands.process.supervisor_path = Some(supervisor);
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
    let work = tempfile::tempdir().expect("projects");
    let repo = work.path().join("shop");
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
    assert_eq!(first["proxy"], "dedicated", "auto without a web listener");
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
    let work = tempfile::tempdir().expect("projects");

    let data = work.path().join("data");
    repository(
        &data,
        Some("version = 1\n[[services]]\nname = \"web\"\nrun = \"x\"\n[data]\nstrategy = \"sqlite-copy\"\n"),
    );
    let missing = work.path().join("missing");
    repository(&missing, None);
    let plain = work.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let shared = work.path().join("shared");
    repository(
        &shared,
        Some(&format!("{SPEC}\n[access]\nproxy = \"shared\"\n")),
    );

    for (name, folder, expected) in [
        ("Data", &data, "[data]"),
        ("Shared", &shared, "needs the web listener"),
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

async fn accepting(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
}

#[tokio::test]
async fn a_restart_reaps_services_a_crashed_server_left_running() {
    let home = tempfile::tempdir().expect("home");
    let work = tempfile::tempdir().expect("projects");
    let (app, state) = app(home.path()).await;
    let repo = work.path().join("slow");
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

    let (status, created) = creating.await.expect("create task");
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["state"], "ready");
    let port = created["services"][0]["port"].as_u64().unwrap() as u16;
    assert!(accepting(port).await);

    // A crash: the server goes away without stopping anything; the Supervisor keeps the
    // service alive.
    drop(app);
    drop(state);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(accepting(port).await, "the service outlived its server");

    let (app, _state) = self::app(home.path()).await;
    assert!(
        !accepting(port).await,
        "the restarted server reaped the orphan"
    );
    let (_, reloaded) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(reloaded["state"], "stopped", "{reloaded}");
    assert_eq!(reloaded["services"][0]["state"], "stopped");
    assert_eq!(reloaded["services"][0]["running"], false);
    assert_eq!(reloaded["url"], Value::Null);
    let (_, logs) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}/logs"),
        Value::Null,
    )
    .await;
    assert!(
        logs["text"].as_str().unwrap_or_default().contains("GET /"),
        "the service log survives the restart: {logs}"
    );

    let (_, restarted) = send(
        &app,
        Method::POST,
        &format!("/api/environments/{id}/start"),
        Value::Null,
    )
    .await;
    assert_eq!(restarted["state"], "ready", "{restarted}");
    let direct = restarted["direct_url"].as_str().unwrap().to_owned();
    let body = reqwest::get(format!("{direct}hello.txt"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(body, "hello from main\n");

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let restarted_port = restarted["services"][0]["port"].as_u64().unwrap() as u16;
    assert!(
        !accepting(restarted_port).await,
        "removal stops the service"
    );
    support::server::write_artifact(
        "environments_restart_e2e.json",
        &json!({ "created": created, "reloaded": reloaded, "logs": logs, "restarted": restarted }),
    );
}

async fn get_with_host(
    port: u16,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, Option<String>, String) {
    let mut request = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .header("host", host);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.expect("response");
    let status = response.status().as_u16();
    let csp = response
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    (status, csp, response.text().await.unwrap_or_default())
}

#[tokio::test]
async fn shared_environments_route_on_the_web_listener_without_operator_admission() {
    let home = tempfile::tempdir().expect("home");
    let work = tempfile::tempdir().expect("projects");
    let (app, state) = app(home.path()).await;
    let repo = work.path().join("shop");
    repository(&repo, Some(SPEC));
    let project_id = project(&app, "Shop", &repo).await;

    let web_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("web");
    let web = web_listener.local_addr().unwrap().port();
    let mut web_config = state.config().web.clone();
    web_config.port = web;
    let web_app = rushdino_server::web_host::router(app.clone(), &web_config).expect("web app");
    state.environments.set_shared_port(web);
    let (stop_web, stopped_web) = tokio::sync::oneshot::channel::<()>();
    let web_task = tokio::spawn(rushdino_server::web_listener::serve(
        web_listener,
        web_app,
        state.environments.clone(),
        std::sync::Arc::new(rushdino_server::web_host::operator_hosts(&web_config)),
        async {
            let _ = stopped_web.await;
        },
    ));
    let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("proxy");
    let proxy = proxy_listener.local_addr().unwrap().port();
    state.environments.set_proxy_port(proxy);
    let proxy_task = tokio::spawn(rushdino_server::environments::proxy::serve(
        proxy_listener,
        state.environments.clone(),
    ));

    let (_, shared) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(shared["state"], "ready", "{shared}");
    assert_eq!(shared["proxy"], "shared", "auto prefers the web listener");
    let shared_id = shared["id"].as_str().unwrap().to_owned();
    assert_eq!(
        shared["url"],
        format!("http://{shared_id}.shop.localhost:{web}/")
    );
    let (_, dedicated) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id, "proxy": "dedicated" }),
    )
    .await;
    assert_eq!(dedicated["proxy"], "dedicated", "{dedicated}");
    let dedicated_id = dedicated["id"].as_str().unwrap().to_owned();
    let shared_host = format!("{shared_id}.shop.localhost:{web}");

    let (status, csp, body) = get_with_host(web, &shared_host, "/hello.txt", &[]).await;
    assert_eq!((status, body.as_str()), (200, "hello from main\n"));
    assert_eq!(
        csp, None,
        "environment bytes are not rewritten by the workspace"
    );

    let (status, _, body) = get_with_host(web, &shared_host, "/api/environments", &[]).await;
    assert_eq!(
        status, 404,
        "the service answers, not the operator API: {body}"
    );
    assert!(!body.contains(&shared_id), "{body}");

    let (status, _, body) =
        get_with_host(web, &format!("localhost:{web}"), "/api/environments", &[]).await;
    assert_eq!(status, 200, "the operator workspace still answers: {body}");
    assert!(body.contains(&shared_id));

    let funnel = get_with_host(
        web,
        &shared_host,
        "/hello.txt",
        &[("tailscale-funnel-request", "?1")],
    )
    .await;
    assert_eq!(funnel.0, 403, "Funnel requests are refused");

    let (status, _, _) = get_with_host(
        web,
        &format!("{dedicated_id}.shop.localhost:{web}"),
        "/hello.txt",
        &[],
    )
    .await;
    assert_eq!(
        status, 404,
        "a dedicated environment is not on the web listener"
    );
    let (status, _, _) = get_with_host(
        proxy,
        &format!("{shared_id}.shop.localhost:{proxy}"),
        "/hello.txt",
        &[],
    )
    .await;
    assert_eq!(
        status, 404,
        "a shared environment is not on the dedicated proxy"
    );
    let (status, _, body) = get_with_host(
        proxy,
        &format!("{dedicated_id}.shop.localhost:{proxy}"),
        "/hello.txt",
        &[],
    )
    .await;
    assert_eq!((status, body.as_str()), (200, "hello from main\n"));

    // The HMR path: an upgrade reaches the service and the connection stays open to it.
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", web))
        .await
        .unwrap();
    tokio::io::AsyncWriteExt::write_all(
        &mut socket,
        format!(
            "GET /hello.txt HTTP/1.1\r\nHost: {shared_host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut reply = vec![0u8; 512];
    let read = tokio::io::AsyncReadExt::read(&mut socket, &mut reply)
        .await
        .unwrap();
    assert!(
        String::from_utf8_lossy(&reply[..read]).starts_with("HTTP/1.0 200"),
        "the upgrade request was forwarded to the service: {}",
        String::from_utf8_lossy(&reply[..read])
    );

    for id in [&shared_id, &dedicated_id] {
        let (status, removed) = send(
            &app,
            Method::DELETE,
            &format!("/api/environments/{id}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{removed}");
    }
    let (status, _, _) = get_with_host(web, &shared_host, "/hello.txt", &[]).await;
    assert_eq!(status, 404);
    let _ = stop_web.send(());
    web_task.await.expect("web listener stops");
    proxy_task.abort();
    support::server::write_artifact(
        "environments_shared_e2e.json",
        &json!({ "shared": shared, "dedicated": dedicated }),
    );
}

#[tokio::test]
async fn owned_environments_are_reused_probed_for_staleness_and_collected_after_release() {
    use rushdino_server::environments::{CreateRequest, Owner, ProxyRequest};

    let home = tempfile::tempdir().expect("home");
    let work = tempfile::tempdir().expect("projects");
    let (app, state) = app(home.path()).await;
    let repo = work.path().join("shop");
    repository(
        &repo,
        Some(&SPEC.replace(
            "echo built > built.txt",
            "printf %s \\\"$RUSHDINO_ENV_URL\\\" > url.txt",
        )),
    );
    let project_id = project(&app, "Shop", &repo).await;
    state.environments.set_proxy_port(28999);
    let owner = Owner {
        workflow_id: Some("work_delivery".into()),
        attempt_id: Some("attempt_prepare".into()),
        ..Owner::default()
    };
    let request = || CreateRequest {
        project_id: project_id.clone(),
        folder_id: None,
        base: None,
        proxy: Some(ProxyRequest::Dedicated),
        owner: owner.clone(),
    };
    let created = state.environments.create(request()).await.expect("create");
    let again = state.environments.create(request()).await.expect("reuse");
    assert_eq!(again.id, created.id, "an attempt creates one environment");
    assert_eq!(created.owner.workflow_id.as_deref(), Some("work_delivery"));
    assert_eq!(
        created.candidate_commit.as_deref(),
        Some(created.base_commit.as_str())
    );
    let url = format!("http://{}.shop.localhost:28999/", created.id);
    assert_eq!(
        std::fs::read_to_string(created.worktree.join("url.txt")).expect("url"),
        url,
        "setup sees RUSHDINO_ENV_URL"
    );

    let probe = state
        .environments
        .probe(&created.id, "/hello.txt")
        .await
        .expect("probe");
    assert_eq!(
        (probe.status, probe.body.as_str()),
        (200, "hello from main\n")
    );
    assert!(!probe.stale && !probe.truncated);

    std::fs::write(
        created.worktree.join("hello.txt"),
        "hello from the change\n",
    )
    .unwrap();
    git(&created.worktree, &["commit", "--quiet", "-am", "change"]);
    let probe = state
        .environments
        .probe(&created.id, "/hello.txt")
        .await
        .expect("probe after commit");
    assert!(probe.stale, "a commit after start makes the evidence stale");
    assert_ne!(probe.head_commit, created.base_commit);

    let port = created.services[0].port.unwrap();
    let released = state
        .environments
        .release(&created.id, std::time::Duration::ZERO)
        .await
        .expect("release");
    assert_eq!(serde_json::to_value(released.state).unwrap(), "stopped");
    assert!(released.expires_at.is_some());
    assert!(!accepting(port).await, "release stops the services");
    assert!(state.environments.probe(&created.id, "/").await.is_err());

    assert_eq!(state.environments.collect_expired().await, 1);
    assert!(state.environments.get(&created.id).await.is_err());
    assert!(
        !created.worktree.exists(),
        "collection removes the worktree"
    );
    support::server::write_artifact(
        "environments_owned_e2e.json",
        &json!({ "created": state.environments.view(&created), "probe": serde_json::to_value(&probe).unwrap() }),
    );
}
