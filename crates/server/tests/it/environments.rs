use crate::support;

use std::{path::Path, process::Command};

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, Provider, ProviderProfile},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

// Own the home and repositories beyond every app incarnation, including the crash test.
struct EnvironmentFixture {
    home: tempfile::TempDir,
    work: tempfile::TempDir,
}

impl EnvironmentFixture {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().expect("home"),
            work: tempfile::tempdir().expect("projects"),
        }
    }

    fn path(&self) -> &Path {
        self.home.path()
    }

    fn work(&self) -> &tempfile::TempDir {
        &self.work
    }
}

impl Drop for EnvironmentFixture {
    fn drop(&mut self) {
        if !self.path().join("data.db").exists() {
            return;
        }
        let home = self.path().canonicalize().expect("fixture home");
        // Never schedule teardown on the test runtime: it may already be stopped.
        let cleanup = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("cleanup runtime")
                .block_on(async {
                    let pool = rushdino_common::test_db::file_pool(&home.join("data.db")).await?;
                    let mut process = AppConfig::load_from_path(&home.join("config.toml"))?
                        .commands
                        .process;
                    process.supervisor_path = Some(support::supervisor_helper());
                    process.supervisor_idle_exit_secs = 1;
                    let environments = rushdino_server::environments::EnvironmentService::new(
                        &home,
                        std::sync::Arc::new(pool),
                        process,
                    );
                    let mut errors = Vec::new();
                    for environment in environments.list().await? {
                        if let Err(error) = environments.stop(&environment.id).await {
                            errors.push(error.to_string());
                        }
                    }
                    // Removed environments have no control directory left. Match only this
                    // fixture's home, and let idle supervisors exit rather than signalling PIDs.
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                    loop {
                        let processes = Command::new("ps").args(["-axo", "command="]).output()?;
                        if !processes.status.success() {
                            errors.push("could not inspect fixture supervisors".to_owned());
                            break;
                        }
                        if !String::from_utf8_lossy(&processes.stdout)
                            .lines()
                            .any(|line| line.contains(home.to_str().expect("temporary home")))
                        {
                            break;
                        }
                        if std::time::Instant::now() >= deadline {
                            errors.push("fixture supervisors did not exit".to_owned());
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    }
                    if errors.is_empty() {
                        Ok(())
                    } else {
                        Err(rushdino_common::AppError::Validation(errors.join("; ")))
                    }
                })
        })
        .join();
        if !matches!(cleanup, Ok(Ok(()))) {
            if std::thread::panicking() {
                eprintln!("environment fixture cleanup failed: {cleanup:?}");
            } else {
                panic!("environment fixture cleanup failed: {cleanup:?}");
            }
        }
    }
}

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
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![profile];
    let supervisor = crate::support::supervisor_helper();
    config.commands.process.supervisor_path = Some(supervisor);
    config.commands.process.supervisor_idle_exit_secs = 1;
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
    let home = EnvironmentFixture::new();
    let (app, state) = app(home.path()).await;
    let work = home.work();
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
    assert!(
        through_proxy(proxy, &host, "/")
            .await
            .is_some_and(|(s, _)| s == 404)
    );

    proxy_task.abort();
    support::server::write_artifact(
        "environments_e2e.json",
        &json!({ "first": first, "second": second, "stopped": stopped, "logs": logs }),
    );
}

const HOOK_SPEC: &str = r#"version = 1

[setup]
run = ["cp hook-ran.txt built.txt"]

[[services]]
name = "web"
run = "exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;

#[tokio::test]
async fn environment_worktrees_get_included_files_and_the_setup_hook() {
    use std::os::unix::fs::PermissionsExt;

    let home = EnvironmentFixture::new();
    let (app, _state) = app(home.path()).await;
    let work = home.work();
    let repo = work.path().join("shop");
    let hooks = repo.join(".rushdino/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
    std::fs::write(repo.join(".worktreeinclude"), ".env\n.env.*\n").unwrap();
    let hook = hooks.join("worktree-setup");
    std::fs::write(
        &hook,
        "#!/bin/sh\nset -eu\ntest -f .env\nprintf '%s\\n%s\\n%s\\n' \"$RUSHDINO_WORKTREE\" \"$RUSHDINO_WORKTREE_SOURCE\" \"$PWD\" > hook-ran.txt\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    repository(&repo, Some(HOOK_SPEC));
    std::fs::write(repo.join(".env"), "SECRET=hunter2\n").unwrap();
    std::fs::write(repo.join(".env.local"), "matched but not ignored\n").unwrap();
    let project_id = project(&app, "Shop", &repo).await;

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["state"], "ready", "{created}");
    let id = created["id"].as_str().unwrap().to_owned();
    let worktree = repo.join(".rushdino/worktrees").join(&id);
    assert_eq!(
        std::fs::read_to_string(worktree.join(".env")).unwrap(),
        "SECRET=hunter2\n",
        "the gitignored included file is copied"
    );
    assert!(
        !worktree.join(".env.local").exists(),
        "an included file that is not gitignored is not copied"
    );
    let ran = std::fs::read_to_string(worktree.join("built.txt")).expect("hook ran before setup");
    let ran: Vec<_> = ran
        .lines()
        .map(|line| Path::new(line).canonicalize().unwrap())
        .collect();
    let worktree = worktree.canonicalize().unwrap();
    assert_eq!(
        ran,
        [
            worktree.clone(),
            repo.canonicalize().unwrap(),
            worktree.clone()
        ],
        "RUSHDINO_WORKTREE, RUSHDINO_WORKTREE_SOURCE and the working directory"
    );

    let (_, second) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(second["state"], "ready", "{second}");
    let second = Path::new(second["worktree"].as_str().unwrap()).to_path_buf();
    assert!(
        !second.join(".rushdino/worktrees").exists(),
        "included files are not copied out of sibling worktrees"
    );

    let (_, logs) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}/logs?service=setup"),
        Value::Null,
    )
    .await;
    let (_, listed) = send(&app, Method::GET, "/api/environments", Value::Null).await;
    for text in [created.to_string(), logs.to_string(), listed.to_string()] {
        assert!(!text.contains("hunter2"), "the secret stays out: {text}");
    }

    git(
        &repo,
        &[
            "update-index",
            "--chmod=-x",
            ".rushdino/hooks/worktree-setup",
        ],
    );
    git(
        &repo,
        &["commit", "--quiet", "-m", "hook loses its executable bit"],
    );
    let (status, refused) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert!(status.is_client_error(), "{status} {refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("worktree-setup is not executable"),
        "{refused}"
    );
    support::server::write_artifact(
        "environment_worktree_setup.json",
        &json!({ "created": created, "logs": logs, "refused": refused }),
    );
}

#[tokio::test]
async fn unsupported_declarations_and_folders_are_refused_before_any_worktree() {
    let home = EnvironmentFixture::new();
    let (app, _state) = app(home.path()).await;
    let work = home.work();

    let data = work.path().join("data");
    repository(
        &data,
        Some(
            "version = 1\n[[services]]\nname = \"web\"\nrun = \"x\"\n[data]\nstrategy = \"sqlite-copy\"\n",
        ),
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

async fn running_fixture() -> (EnvironmentFixture, u16) {
    let fixture = EnvironmentFixture::new();
    let (app, _state) = app(fixture.path()).await;
    let repo = fixture.work().path().join("shop");
    repository(&repo, Some(SPEC));
    let project_id = project(&app, "Cleanup", &repo).await;
    let (status, created) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["state"], "ready", "{created}");
    let port = created["services"][0]["port"].as_u64().unwrap() as u16;
    assert!(accepting(port).await);
    (fixture, port)
}

#[tokio::test]
async fn fixture_cleanup_survives_assertion_unwind_and_task_cancellation() {
    for unwind in [true, false] {
        let (ready, started) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let (fixture, port) = running_fixture().await;
            ready
                .send((
                    port,
                    fixture.path().to_path_buf(),
                    fixture.work().path().to_path_buf(),
                ))
                .expect("fixture started");
            assert!(!unwind, "intentional fixture assertion unwind");
            std::future::pending::<()>().await;
            drop(fixture);
        });
        let (port, home, work) = started.await.expect("running service");
        if !unwind {
            task.abort();
        }
        let error = task.await.expect_err("test task must not finish normally");
        assert_eq!(error.is_panic(), unwind, "{error}");
        assert_eq!(error.is_cancelled(), !unwind, "{error}");
        assert!(!accepting(port).await, "fixture stopped its service");
        assert!(!home.exists(), "home removed after services stopped");
        assert!(
            !work.exists(),
            "repositories removed after services stopped"
        );
    }
}

#[test]
fn fixture_cleanup_survives_the_test_runtime() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime");
    let (fixture, port) = runtime.block_on(running_fixture());
    let home = fixture.path().to_path_buf();
    let work = fixture.work().path().to_path_buf();
    drop(runtime);
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok(),
        "service survives runtime shutdown until the fixture cleans it up"
    );
    drop(fixture);
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
    assert!(!home.exists());
    assert!(!work.exists());
}

#[tokio::test]
async fn a_restart_reaps_services_a_crashed_server_left_running() {
    let home = EnvironmentFixture::new();
    let work = home.work();
    let (app, state) = app(home.path()).await;
    let repo = work.path().join("slow");
    repository(
        &repo,
        Some(&SPEC.replace(
            "echo built > built.txt",
            "touch setup-ready; while [ ! -f setup-release ]; do sleep 0.02; done",
        )),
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

    let worktree = repo.join(".rushdino/worktrees").join(&id);
    support::server::wait_until("setup gate ready", || async {
        worktree.join("setup-ready").exists().then_some(())
    })
    .await;
    std::fs::write(worktree.join("setup-release"), "").expect("release setup");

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
    let home = EnvironmentFixture::new();
    let work = home.work();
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
    let web_app =
        rushdino_server::web_host::router(app.clone(), &web_config, state.browser_sessions.clone())
            .expect("web app");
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

    let (status, _, _) =
        get_with_host(web, &format!("localhost:{web}"), "/api/environments", &[]).await;
    assert_eq!(
        status, 401,
        "the operator workspace needs a browser session"
    );
    let session = support::browser_session(&state, web).await;
    let (status, _, body) = get_with_host(
        web,
        &format!("localhost:{web}"),
        "/api/environments",
        &[("x-rushdino-session", &session)],
    )
    .await;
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

    let home = EnvironmentFixture::new();
    let work = home.work();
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
        node_id: Some("prepare".into()),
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

fn sqlite_rows(path: &Path) -> String {
    let output = Command::new("python3")
        .arg("-c")
        .arg("import sqlite3, sys; print(sqlite3.connect(sys.argv[1]).execute('SELECT group_concat(name) FROM items').fetchone()[0])")
        .arg(path)
        .output()
        .expect("python3");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

const SQLITE_SPEC: &str = r#"version = 1

[setup]
run = ["env > setup-env.txt"]

[data]
strategy = "sqlite-copy"
source = "data/dev.sqlite"
seed = "python3 -c \"import os, sqlite3; db = sqlite3.connect(os.environ['RUSHDINO_ENV_DATABASE_PATH']); db.execute(\\\"INSERT INTO items VALUES ('seeded')\\\"); db.commit()\""

[[services]]
name = "web"
run = "printf '%s' \"$RUSHDINO_ENV_DATABASE_PATH\" > service-db.txt; exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;

/// The prototype gets its own copy of the project's SQLite file: seed and services write the
/// copy, the user's database stays as it was, and removing the environment removes the copy.
#[tokio::test]
async fn sqlite_copy_gives_the_prototype_its_own_seeded_database() {
    let home = EnvironmentFixture::new();
    let (app, _state) = app(home.path()).await;
    let work = home.work();
    let repo = work.path().join("notes");
    std::fs::create_dir_all(repo.join("data")).unwrap();
    std::fs::write(repo.join(".gitignore"), "data/\n").unwrap();
    repository(&repo, Some(SQLITE_SPEC));
    let source = repo.join("data/dev.sqlite");
    let made = Command::new("python3")
        .arg("-c")
        .arg("import sqlite3, sys; db = sqlite3.connect(sys.argv[1]); db.execute('PRAGMA journal_mode=WAL'); db.execute('CREATE TABLE items (name TEXT)'); db.execute(\"INSERT INTO items VALUES ('a'), ('b')\"); db.commit()")
        .arg(&source)
        .status()
        .expect("python3");
    assert!(made.success());
    let project_id = project(&app, "Notes", &repo).await;

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["data_strategy"], "sqlite-copy");
    assert_eq!(created["data_ref"], "data/dev.sqlite");
    let id = created["id"].as_str().unwrap().to_owned();
    let worktree = repo.join(".rushdino/worktrees").join(&id);
    let copy = worktree.join("data/dev.sqlite");
    assert_eq!(sqlite_rows(&copy), "a,b,seeded", "seed wrote the copy");
    assert_eq!(
        sqlite_rows(&source),
        "a,b",
        "the user's database is untouched"
    );
    let served = std::fs::read_to_string(worktree.join("service-db.txt")).unwrap();
    assert_eq!(
        Path::new(&served).canonicalize().unwrap(),
        copy.canonicalize().unwrap()
    );
    let setup_env = std::fs::read_to_string(worktree.join("setup-env.txt")).unwrap();
    assert!(setup_env.contains("RUSHDINO_ENV_DATABASE_PATH="));
    assert!(
        !setup_env.contains("CARGO_MANIFEST_DIR"),
        "setup gets none of the server's variables"
    );

    for action in ["stop", "start"] {
        let (_, record) = send(
            &app,
            Method::POST,
            &format!("/api/environments/{id}/{action}"),
            Value::Null,
        )
        .await;
        assert_ne!(record["state"], "failed", "{record}");
    }
    assert_eq!(
        sqlite_rows(&copy),
        "a,b,seeded",
        "start does not seed again"
    );

    let (status, removed) = send(
        &app,
        Method::DELETE,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(!copy.exists(), "the copy goes with the worktree");
    assert_eq!(sqlite_rows(&source), "a,b");
}

/// Retired declarations cannot provision, and old records cannot silently orphan an external
/// database during removal or handoff.
#[tokio::test]
async fn retired_postgres_strategy_is_refused_and_legacy_resources_stay_tracked() {
    let home = EnvironmentFixture::new();
    let (app, state) = app(home.path()).await;
    let work = home.work();
    let repo = work.path().join("shop");
    repository(
        &repo,
        Some(&format!(
            "{SPEC}\n[data]\nstrategy = \"postgres-template\"\nsource = \"shop_seed\"\n"
        )),
    );
    let project_id = project(&app, "Shop", &repo).await;
    let (status, refused) = send(
        &app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("strategy"), "{refused}");
    assert!(state.environments.list().await.unwrap().is_empty());
    assert!(!repo.join(".rushdino/worktrees").exists());

    std::fs::write(repo.join(".rushdino/environment.toml"), SPEC).unwrap();
    git(&repo, &["add", ".rushdino/environment.toml"]);
    git(
        &repo,
        &["commit", "--quiet", "-m", "Use supported strategy"],
    );
    let (id, worktree) = create_environment(&app, &project_id).await;
    let database = format!("rushdino_env_{id}");
    sqlx::query("UPDATE workflow_environments SET data_strategy = 'postgres-template', data_ref = ? WHERE id = ?")
        .bind(&database)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    for (method, path, body) in [
        (
            Method::DELETE,
            format!("/api/environments/{id}"),
            Value::Null,
        ),
        (
            Method::POST,
            format!("/api/environments/{id}/handoff"),
            json!({"action": "discard"}),
        ),
    ] {
        let (status, refused) = send(&app, method, &path, body).await;
        assert!(!status.is_success(), "{status} {refused}");
        assert!(refused.to_string().contains(&database), "{refused}");
        let kept = state.environments.get(&id).await.unwrap();
        assert_eq!(kept.data_ref.as_deref(), Some(database.as_str()));
        assert!(!kept.state.is_final());
        assert!(worktree.exists());
    }

    // An operator confirms external cleanup before allowing worktree removal.
    sqlx::query("UPDATE workflow_environments SET data_ref = NULL WHERE id = ?")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await
        .unwrap();
    let (status, removed) = send(
        &app,
        Method::DELETE,
        &format!("/api/environments/{id}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(!worktree.exists());
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository whose own config carries the identity merges commit with and which ignores
/// what setup builds.
fn handoff_repository(dir: &Path) {
    repository(dir, Some(SPEC));
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    std::fs::write(dir.join(".gitignore"), "built.txt\n").unwrap();
    git(dir, &["add", ".gitignore"]);
    git(dir, &["commit", "--quiet", "-m", "Ignore build output"]);
}

async fn create_environment(app: &axum::Router, project_id: &str) -> (String, std::path::PathBuf) {
    let (status, created) = send(
        app,
        Method::POST,
        "/api/environments",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    (
        created["id"].as_str().unwrap().to_owned(),
        Path::new(created["worktree"].as_str().unwrap()).to_path_buf(),
    )
}

async fn hand_off(app: &axum::Router, id: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Method::POST,
        &format!("/api/environments/{id}/handoff"),
        body,
    )
    .await
}

/// Merge goes through the worktree first, so a conflict never reaches the user's checkout; a
/// merged or discarded environment keeps its row without worktree, and a second click returns
/// the first result.
#[tokio::test]
async fn handoff_merges_into_the_checked_out_base_or_discards_and_keeps_a_trace() {
    let home = EnvironmentFixture::new();
    let (app, _state) = app(home.path()).await;
    let work = home.work();
    let repo = work.path().join("shop");
    handoff_repository(&repo);
    let project_id = project(&app, "Shop", &repo).await;

    let (id, worktree) = create_environment(&app, &project_id).await;
    std::fs::write(worktree.join("prototype.txt"), "prototype\n").unwrap();
    let (_, preflight) = send(
        &app,
        Method::GET,
        &format!("/api/environments/{id}/handoff"),
        Value::Null,
    )
    .await;
    assert_eq!(preflight["base_ref"], "main", "{preflight}");
    assert_eq!(preflight["checkout_branch"], "main");
    assert_eq!(preflight["worktree_dirty"], true);
    let (status, dirty) = hand_off(&app, &id, json!({"action": "merge"})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{dirty}");
    assert_eq!(dirty["code"], "worktree_dirty");
    git(&worktree, &["add", "prototype.txt"]);
    git(&worktree, &["commit", "--quiet", "-m", "Add the prototype"]);

    // The user moved on meanwhile: main has its own commit and a dirty checkout.
    std::fs::write(repo.join("notes.txt"), "user work\n").unwrap();
    let (_, checkout_dirty) = hand_off(&app, &id, json!({"action": "merge"})).await;
    assert_eq!(checkout_dirty["code"], "checkout_dirty", "{checkout_dirty}");
    git(&repo, &["add", "notes.txt"]);
    git(&repo, &["commit", "--quiet", "-m", "User work"]);

    let (status, merged) = hand_off(&app, &id, json!({"action": "merge"})).await;
    assert_eq!(status, StatusCode::OK, "{merged}");
    assert_eq!(merged["environment"]["state"], "handed_off");
    assert_eq!(merged["outcome"]["changed"], true);
    assert!(merged["environment"]["expires_at"].is_string());
    assert_eq!(
        std::fs::read_to_string(repo.join("prototype.txt")).unwrap(),
        "prototype\n"
    );
    assert!(git_out(&repo, &["log", "-1", "--format=%s"]).starts_with("Merge branch"));
    assert!(!worktree.exists(), "the worktree goes with the handoff");
    let (_, again) = hand_off(&app, &id, json!({"action": "merge"})).await;
    assert_eq!(again["outcome"]["changed"], false, "{again}");
    let (status, restart) = send(
        &app,
        Method::POST,
        &format!("/api/environments/{id}/start"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{restart}");

    // A conflicting prototype stops in its worktree; main does not move.
    let (conflicting, conflict_tree) = create_environment(&app, &project_id).await;
    std::fs::write(conflict_tree.join("hello.txt"), "from the prototype\n").unwrap();
    git(
        &conflict_tree,
        &["commit", "--quiet", "-am", "Prototype hello"],
    );
    std::fs::write(repo.join("hello.txt"), "from the user\n").unwrap();
    git(&repo, &["commit", "--quiet", "-am", "User hello"]);
    let main_before = git_out(&repo, &["rev-parse", "HEAD"]);
    let (status, refused) = hand_off(&app, &conflicting, json!({"action": "merge"})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "merge_conflict");
    assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), main_before);
    assert!(git_out(&repo, &["status", "--porcelain"]).is_empty());
    assert!(
        git_out(&conflict_tree, &["status", "--porcelain"]).is_empty(),
        "merge aborted"
    );

    let (_, unmerged) = hand_off(
        &app,
        &conflicting,
        json!({"action": "discard", "delete_branch": true}),
    )
    .await;
    assert_eq!(unmerged["code"], "branch_not_merged", "{unmerged}");
    let (status, discarded) = hand_off(&app, &conflicting, json!({"action": "discard"})).await;
    assert_eq!(status, StatusCode::OK, "{discarded}");
    assert_eq!(discarded["environment"]["state"], "discarded");
    assert!(!conflict_tree.exists());
    let branch = discarded["environment"]["branch"].as_str().unwrap();
    assert!(
        !git_out(&repo, &["branch", "--list", branch]).is_empty(),
        "discard keeps the branch"
    );
    let (_, list) = send(&app, Method::GET, "/api/environments", Value::Null).await;
    assert_eq!(
        list["items"].as_array().unwrap().len(),
        2,
        "rows stay as a trace"
    );
    let (_, none) = send(
        &app,
        Method::GET,
        "/api/environments?taskId=task_none",
        Value::Null,
    )
    .await;
    assert_eq!(none["items"], json!([]));
}

/// A pull request pushes the branch and opens a draft through `gh` once; a later click, or a
/// pull request that already exists, returns the recorded URL.
#[tokio::test]
async fn handoff_opens_one_draft_pull_request_through_gh() {
    use std::os::unix::fs::PermissionsExt;
    let home = EnvironmentFixture::new();
    let (app, state) = app(home.path()).await;
    let tools = tempfile::tempdir().expect("tools");
    let calls = tools.path().join("calls.log");
    let gh = tools.path().join("gh");
    let signed_out = tools.path().join("signed-out");
    let existing = tools.path().join("existing");
    std::fs::write(
        &gh,
        format!(
            r#"#!/bin/sh
echo "$*" >> '{calls}'
case "$1 $2" in
  "auth status") [ -e '{signed_out}' ] && exit 1; exit 0 ;;
  "pr list") if [ -e '{existing}' ]; then echo '[{{"url":"https://github.com/acme/shop/pull/3","state":"OPEN","isDraft":true}}]'; else echo '[]'; fi ;;
  "pr create") echo 'Creating draft pull request'; echo 'https://github.com/acme/shop/pull/7' ;;
esac
"#,
            calls = calls.display(),
            signed_out = signed_out.display(),
            existing = existing.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    state.environments.set_gh(gh);

    let work = home.work();
    let repo = work.path().join("shop");
    handoff_repository(&repo);
    let project_id = project(&app, "Shop", &repo).await;
    let (lonely, _) = create_environment(&app, &project_id).await;
    let (_, no_remote) = hand_off(&app, &lonely, json!({"action": "pull_request"})).await;
    assert_eq!(no_remote["code"], "no_remote", "{no_remote}");

    let origin = work.path().join("origin.git");
    git(
        work.path(),
        &["init", "--quiet", "--bare", origin.to_str().unwrap()],
    );
    git(
        &repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    std::fs::write(&signed_out, "").unwrap();
    let (_, signed) = hand_off(&app, &lonely, json!({"action": "pull_request"})).await;
    assert_eq!(signed["code"], "gh_signed_out", "{signed}");
    std::fs::remove_file(&signed_out).unwrap();

    let (status, opened) = hand_off(&app, &lonely, json!({"action": "pull_request"})).await;
    assert_eq!(status, StatusCode::OK, "{opened}");
    assert_eq!(
        opened["outcome"]["pr_url"],
        "https://github.com/acme/shop/pull/7"
    );
    assert_eq!(opened["outcome"]["changed"], true);
    assert_eq!(
        opened["environment"]["pr_url"],
        "https://github.com/acme/shop/pull/7"
    );
    assert_eq!(
        opened["environment"]["state"], "ready",
        "the prototype keeps running"
    );
    let branch = opened["environment"]["branch"].as_str().unwrap().to_owned();
    assert!(
        !git_out(&origin, &["branch", "--list", &branch]).is_empty(),
        "branch pushed"
    );
    let (_, again) = hand_off(&app, &lonely, json!({"action": "pull_request"})).await;
    assert_eq!(again["outcome"]["changed"], false, "{again}");
    let log = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(log.matches("pr create").count(), 1, "{log}");
    let create = log
        .lines()
        .find(|line| line.starts_with("pr create"))
        .unwrap();
    assert!(
        create.contains("--draft --base main --head ") && create.contains("--body-file "),
        "{create}"
    );

    std::fs::write(&existing, "").unwrap();
    let (second, _) = create_environment(&app, &project_id).await;
    let (_, adopted) = hand_off(&app, &second, json!({"action": "pull_request"})).await;
    assert_eq!(
        adopted["outcome"]["pr_url"], "https://github.com/acme/shop/pull/3",
        "{adopted}"
    );
    assert_eq!(adopted["outcome"]["changed"], false);
    let log = std::fs::read_to_string(&calls).unwrap();
    assert_eq!(
        log.matches("pr create").count(),
        1,
        "no second pull request: {log}"
    );

    for id in [&lonely, &second] {
        let (status, removed) = send(
            &app,
            Method::DELETE,
            &format!("/api/environments/{id}"),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{removed}");
    }
}

/// A node retried after the operator discarded its environment gets a new one; the old row
/// stays, detached from the node.
#[tokio::test]
async fn a_retried_node_creates_again_after_its_environment_was_discarded() {
    use rushdino_server::environments::{CreateRequest, HandoffAction, Owner};

    let home = EnvironmentFixture::new();
    let work = home.work();
    let (app, state) = app(home.path()).await;
    let repo = work.path().join("shop");
    handoff_repository(&repo);
    let project_id = project(&app, "Shop", &repo).await;
    let request = || CreateRequest {
        project_id: project_id.clone(),
        folder_id: None,
        base: Some("main".into()),
        proxy: None,
        owner: Owner {
            workflow_id: Some("work_delivery".into()),
            node_id: Some("prepare".into()),
            ..Owner::default()
        },
    };
    let first = state.environments.create(request()).await.expect("create");
    assert_eq!(first.base_ref.as_deref(), Some("main"));
    state
        .environments
        .handoff(
            &first.id,
            HandoffAction::Discard {
                delete_branch: false,
            },
            None,
        )
        .await
        .expect("discard");
    let second = state.environments.create(request()).await.expect("retry");
    assert_ne!(second.id, first.id);
    let old = state.environments.get(&first.id).await.expect("trace");
    assert_eq!(old.state.as_str(), "discarded");
    assert_eq!(old.owner.workflow_id.as_deref(), Some("work_delivery"));
    assert_eq!(old.owner.node_id, None);
    state.environments.remove(&second.id).await.expect("remove");
}
