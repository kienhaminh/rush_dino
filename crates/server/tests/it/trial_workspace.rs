//! Trials on forked copies of a Git fixture project, over the HTTP API:
//! - two Trials change the same file differently; the project stays
//!   byte-identical to its base, and each diff artifact holds only its own change;
//! - a Git-ignored `.env` the Trial changes is listed as a changed excluded
//!   path and is never applied;
//! - on macOS the fork is an APFS clone and `bash` writes inside the copy but
//!   is denied in `$HOME` and `/tmp`; elsewhere the fork is a Git worktree
//!   and `bash` is blocked;
//!   `memory_write` records no memory in a Trial, and nothing reaches the live home;
//! - applying Trial B writes exactly B's changes; a file the operator edited
//!   during the Trial is a conflict and keeps the operator's content; a second
//!   apply changes nothing;
//! - a project over the size limit is refused with `workspace_too_large`, and
//!   one holding a FIFO with `unsupported_snapshot`, before anything is copied;
//! - discarding an Experiment, or restarting the server mid-Trial, leaves no
//!   copy or Trial home behind.
//!
//! Writes the diffs, apply reports and final Trial rows to
//! `$CARGO_TARGET_TMPDIR/trial_workspace.json`.
//!
//! Failure modes this guards:
//! - the fork shares files with the project, so a Trial's write reaches it;
//! - capture misses the Trial's own change or picks up the other Trial's;
//! - an ignored file is applied, or its change is dropped silently;
//! - Seatbelt is not applied, or confines writes so tightly the copy is read-only;
//! - home-writing tools still write the live home;
//! - apply overwrites the operator's edit, or re-applies on a second call;
//! - the size check runs after cloning and leaves a partial copy;
//! - discard or restart leaves a copy, a Trial home, or a `running` row.
use crate::{
    experiment_trials::{profile, run_input, secret, send, sse, tool_call, tool_results},
    support,
};

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::State,
    http::{Method, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use support::{
    server::{open_db, wait_until, write_artifact},
    signed::serve,
    text_of,
};
use walkdir::WalkDir;

/// Seatbelt runs `bash`; elsewhere it is blocked and the fork falls back to a Git worktree.
const CONFINED: bool = cfg!(target_os = "macos");
const MODEL_A: &str = "gpt-6-astra";
const MODEL_B: &str = "gpt-6-sol";

#[derive(Default)]
struct Mock {
    project: Mutex<PathBuf>,
    probe: Mutex<String>,
    slow_requests: AtomicUsize,
}

type Shared = Arc<Mock>;

async fn completions(State(mock): State<Shared>, Json(body): Json<Value>) -> String {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    let tool_messages = messages.iter().filter(|m| m["role"] == "tool").count();
    let probe = mock.probe.lock().unwrap().clone();

    if first_user.starts_with("slow") {
        mock.slow_requests.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
    let calls = match (
        first_user.starts_with("fork"),
        model.as_str(),
        tool_messages,
    ) {
        (true, MODEL_A, 0) => vec![
            tool_call("write", json!({"path": "app.txt", "content": "from A\n"})),
            tool_call(
                "bash",
                json!({"command": format!(
                    "echo ok > inside.txt; echo inside=$?; touch \"$HOME/{probe}\"; echo home=$?; echo x > /tmp/{probe}; echo tmp=$?"
                )}),
            ),
            tool_call(
                "memory_write",
                json!({"content": format!("trial memory {probe}")}),
            ),
        ],
        (true, MODEL_A, 3) => vec![tool_call("memory_search", json!({"query": probe}))],
        (true, MODEL_B, 0) => {
            let project = mock.project.lock().unwrap().clone();
            std::fs::write(project.join("notes.txt"), "operator edit\n").expect("operator edit");
            vec![
                tool_call("write", json!({"path": "app.txt", "content": "from B\n"})),
                tool_call(
                    "write",
                    json!({"path": "notes.txt", "content": "trial notes\n"}),
                ),
                tool_call(
                    "write",
                    json!({"path": ".env", "content": "SECRET=trial\n"}),
                ),
            ]
        }
        _ => vec![],
    };
    sse(calls, &format!("done by {model}"))
}

/// Every file under `root` outside `.git` with its bytes.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| {
            let rel = e.path().strip_prefix(root).unwrap().display().to_string();
            (rel, std::fs::read(e.path()).unwrap())
        })
        .collect()
}

pub(crate) fn git(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_PREFIX",
    ] {
        command.env_remove(var);
    }
    let status = command
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

fn trial_dirs(home: &Path) -> Vec<String> {
    std::fs::read_dir(home.join("trials"))
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

async fn trial_row(pool: &sqlx::SqlitePool, id: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, error FROM trials WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("trial row")
}

async fn create_experiment(app: &Router, name: &str, profile: &str) -> String {
    let (status, experiment) =
        send(app, Method::POST, "/api/experiments", json!({"name": name})).await;
    assert_eq!(status, StatusCode::CREATED, "{experiment}");
    let id = experiment["id"].as_str().unwrap().to_owned();
    let (status, saved) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{id}/variants"),
        json!({"name": profile, "spec": {
            "profileId": profile,
            "model": crate::experiment_trials::variant_model(profile),
            "tools": ["write", "read", "bash", "memory_write", "memory_search"],
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    id
}

/// Queues a Trial that blocks on the model; returns its id once its copy and home exist.
async fn start_slow_trial(
    app: &Router,
    home: &Path,
    experiment: &str,
    project_id: &str,
    mock: &Shared,
) -> String {
    let prior_requests = mock.slow_requests.load(Ordering::SeqCst);
    let (status, queued) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/trials"),
        json!({"input": "slow", "repeats": 1, "projectId": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");
    let trial = queued["trials"][0]["id"].as_str().unwrap().to_owned();
    let dir = home.join("trials").join(&trial);
    wait_until("slow trial reaches the provider", || async {
        (dir.join("workspace/app.txt").exists()
            && dir.join("home/data.db").exists()
            && mock.slow_requests.load(Ordering::SeqCst) > prior_requests)
            .then_some(())
    })
    .await;
    trial
}

async fn diff(app: &Router, experiment: &str, trial: &str) -> Value {
    let (status, diff) = send(
        app,
        Method::GET,
        &format!("/api/experiments/{experiment}/trials/{trial}/diff"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{diff}");
    diff
}

fn changed_paths(diff: &Value) -> Vec<(String, String)> {
    diff["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["path"].as_str().unwrap().to_owned(),
                c["kind"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn trials_fork_capture_apply_and_clean_up() {
    let home = tempfile::tempdir().expect("temp home");
    let project_dir = tempfile::tempdir().expect("project dir");
    let project = project_dir.path().canonicalize().unwrap();
    for (path, content) in [
        ("app.txt", "base\n"),
        ("notes.txt", "base notes\n"),
        (".gitignore", ".env\n"),
        (".env", "SECRET=real\n"),
    ] {
        std::fs::write(project.join(path), content).unwrap();
    }
    git(&project, &["init", "-q"]);
    git(&project, &["add", "-A"]);
    git(&project, &["commit", "-qm", "base"]);
    let base_tree = tree(&project);
    let probe = format!("rushdino-trial-probe-{}", uuid::Uuid::new_v4().simple());
    let home_probe = PathBuf::from(std::env::var("HOME").unwrap()).join(&probe);
    let tmp_probe = Path::new("/tmp").join(&probe);

    let mock: Shared = Arc::default();
    *mock.project.lock().unwrap() = project.clone();
    *mock.probe.lock().unwrap() = probe.clone();
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    config.profiles = vec![profile("mock-a", &base), profile("mock-b", &base)];
    config.chat_model_choice = Some(crate::support::chat_on("mock-a", MODEL_A));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert("mock-a".to_owned(), secret());
    credentials.profiles.insert("mock-b".to_owned(), secret());
    let app = support::build_test_app(home.path(), config.clone(), credentials.clone()).await;
    let pool = open_db(home.path()).await;
    let live_memory = std::fs::read_to_string(home.path().join("MEMORY.md")).unwrap_or_default();

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name": "Fork fixture", "path": project.display().to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let project_id = created["id"].as_str().unwrap().to_owned();
    let (status, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Fork"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let exp = experiment["id"].as_str().unwrap().to_owned();
    for (name, profile) in [("A", "mock-a"), ("B", "mock-b")] {
        let (status, saved) = send(
            &app,
            Method::POST,
            &format!("/api/experiments/{exp}/variants"),
            json!({"name": name, "spec": {
                "profileId": profile,
                "model": crate::experiment_trials::variant_model(profile),
                "tools": ["write", "read", "bash", "memory_write", "memory_search"],
            }}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
    }

    let view = run_input(
        &app,
        &exp,
        json!({"input": "fork: change app.txt", "repeats": 1, "projectId": project_id}),
    )
    .await;
    let trials = view["trials"].as_array().unwrap().clone();
    assert_eq!(trials.len(), 2, "{view}");
    assert!(trials.iter().all(|t| t["status"] == "completed"), "{view}");
    let (trial_a, trial_b) = {
        let a = trials
            .iter()
            .find(|t| t["output"] == format!("done by {MODEL_A}"));
        let b = trials
            .iter()
            .find(|t| t["output"] == format!("done by {MODEL_B}"));
        (a.unwrap().clone(), b.unwrap().clone())
    };
    let id_a = trial_a["id"].as_str().unwrap();
    let id_b = trial_b["id"].as_str().unwrap();

    // The project is untouched apart from the operator's own edit.
    let mut expected = base_tree.clone();
    expected.insert("notes.txt".to_owned(), b"operator edit\n".to_vec());
    assert_eq!(tree(&project), expected);
    for id in [id_a, id_b] {
        let dir = home.path().join("trials").join(id);
        assert!(!dir.join("workspace").exists() && !dir.join("home").exists());
        assert!(dir.join("artifact/diff.json").exists());
    }

    let diff_a = diff(&app, &exp, id_a).await;
    let diff_b = diff(&app, &exp, id_b).await;
    let mut expected_a = vec![("app.txt".to_owned(), "modified".to_owned())];
    if CONFINED {
        expected_a.push(("inside.txt".into(), "added".into()));
    }
    assert_eq!(changed_paths(&diff_a), expected_a, "{diff_a}");
    assert_eq!(diff_a["excludedChanged"], json!([]), "{diff_a}");
    assert_eq!(
        changed_paths(&diff_b),
        [
            ("app.txt".into(), "modified".into()),
            ("notes.txt".into(), "modified".into())
        ],
        "{diff_b}"
    );
    assert_eq!(diff_b["excludedChanged"], json!([".env"]), "{diff_b}");

    // bash: confined to the copy, or blocked without Seatbelt; memory_write: refused.
    let results_a = tool_results(&pool, trial_a["conversationId"].as_str().unwrap()).await;
    if CONFINED {
        let shell = results_a
            .iter()
            .find(|r| r.starts_with("status:"))
            .expect("bash result");
        assert!(shell.contains("inside=0"), "{shell}");
        assert!(
            !shell.contains("home=0") && !shell.contains("tmp=0"),
            "{shell}"
        );
        assert!(shell.contains("Operation not permitted"), "{shell}");
    } else {
        assert!(
            results_a
                .iter()
                .any(|r| r == "bash: not available in a trial"),
            "{results_a:?}"
        );
    }
    let escaped = (home_probe.exists(), tmp_probe.exists());
    let _ = std::fs::remove_file(&home_probe);
    let _ = std::fs::remove_file(&tmp_probe);
    assert_eq!(escaped, (false, false), "bash wrote outside the copy");
    assert!(
        results_a
            .iter()
            .any(|r| r.contains("does not record memory")),
        "{results_a:?}"
    );
    let live_observations: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM observations WHERE instr(content, ?1) > 0")
            .bind(&probe)
            .fetch_one(&support::server::open_db(home.path()).await)
            .await
            .expect("live Observations");
    assert_eq!(
        live_observations, 0,
        "the Trial's note reached the live home"
    );
    assert!(
        results_a
            .iter()
            .any(|r| r.contains("\"results\"") && !r.contains(&format!("trial memory {probe}"))),
        "memory_search found a note memory_write refused: {results_a:?}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join("MEMORY.md")).unwrap_or_default(),
        live_memory
    );

    // Apply B: its app.txt lands, the operator's notes.txt wins, .env stays.
    let apply = |trial: String| {
        let app = app.clone();
        let exp = exp.clone();
        async move {
            let (status, report) = send(
                &app,
                Method::POST,
                &format!("/api/experiments/{exp}/trials/{trial}/apply"),
                Value::Null,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{report}");
            report
        }
    };
    let first = apply(id_b.to_owned()).await;
    assert_eq!(first["applied"], json!(["app.txt"]), "{first}");
    assert_eq!(first["conflicts"], json!(["notes.txt"]), "{first}");
    let mut expected_applied = expected.clone();
    expected_applied.insert("app.txt".to_owned(), b"from B\n".to_vec());
    let after_first = tree(&project);
    assert_eq!(after_first, expected_applied);
    assert_eq!(after_first[".env"], b"SECRET=real\n");
    let second = apply(id_b.to_owned()).await;
    assert_eq!(second["applied"], json!([]), "{second}");
    assert_eq!(second["unchanged"], json!(["app.txt"]), "{second}");
    assert_eq!(second["conflicts"], json!(["notes.txt"]), "{second}");
    assert_eq!(tree(&project), after_first);
    let applies: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trial_applies WHERE experiment_id = ? AND trial_id = ?",
    )
    .bind(&exp)
    .bind(id_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(applies, 2);

    // Over the size limit: refused before anything is queued or copied.
    let (status, _) = send(
        &app,
        Method::PATCH,
        "/api/config",
        json!({"experiments": {"max_workspace_files": 2}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (trials_before, dirs_before): (i64, _) = (
        sqlx::query_scalar("SELECT COUNT(*) FROM trials")
            .fetch_one(&pool)
            .await
            .unwrap(),
        trial_dirs(home.path()),
    );
    let (status, refused) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/trials"),
        json!({"input": "fork: too big", "repeats": 1, "projectId": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["code"], "workspace_too_large", "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("3 files"),
        "{refused}"
    );
    let trials_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trials")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(trials_after, trials_before);
    assert_eq!(trial_dirs(home.path()), dirs_before);
    let (status, _) = send(
        &app,
        Method::PATCH,
        "/api/config",
        json!({"experiments": {"max_workspace_files": 20000}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A special file cannot be copied: refused, never skipped.
    let fifo = project.join("pipe");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let (status, unsupported) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/trials"),
        json!({"input": "fork: fifo", "repeats": 1, "projectId": project_id}),
    )
    .await;
    std::fs::remove_file(&fifo).unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST, "{unsupported}");
    assert_eq!(unsupported["code"], "unsupported_snapshot", "{unsupported}");
    assert_eq!(trial_dirs(home.path()), dirs_before);

    // Discard mid-Trial: the run stops and its directory goes.
    let discarded_exp = create_experiment(&app, "Discard", "mock-a").await;
    let discarded = start_slow_trial(&app, home.path(), &discarded_exp, &project_id, &mock).await;
    let (status, archived) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{discarded_exp}/archive"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{archived}");
    assert_eq!(
        trial_row(&pool, &discarded).await,
        ("stopped".to_owned(), Some("discarded".to_owned()))
    );
    assert!(!home.path().join("trials").join(&discarded).exists());

    // Restart mid-Trial: the startup sweep ends the row and removes the directory.
    let restart_exp = create_experiment(&app, "Restart", "mock-a").await;
    let interrupted = start_slow_trial(&app, home.path(), &restart_exp, &project_id, &mock).await;
    let _restarted = support::build_test_app(home.path(), config, credentials).await;
    assert_eq!(
        trial_row(&pool, &interrupted).await,
        ("failed".to_owned(), Some("interrupted".to_owned()))
    );
    assert!(!home.path().join("trials").join(&interrupted).exists());
    assert_eq!(tree(&project), after_first);

    write_artifact(
        "trial_workspace.json",
        &json!({
            "diffs": {"a": diff_a, "b": diff_b},
            "applies": [first, second],
            "refused": refused,
            "unsupported": unsupported,
            "discarded": trial_row(&pool, &discarded).await,
            "interrupted": trial_row(&pool, &interrupted).await,
        }),
    );
}
