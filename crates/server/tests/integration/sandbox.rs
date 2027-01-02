use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use crate::common::{MockModel, TEST_SECRET, send_json, signed_request, text_chunk, tool_chunk};
use axum::{
    Router,
    http::{Method, StatusCode},
};
use rushdino_agent::{
    react_loop::ModelClient,
    sandbox::{Sandbox, SandboxConfig, TurnSandboxRequest, canonicalize_path},
    session::SessionStore,
    tool_registry::Tool,
    tools::BashTool,
};
use rushdino_common::config::SandboxSection;
use rushdino_server::{
    AppState, build_router,
    runtime::{TurnContext, run_turn_with, start_tasks},
};
use serde_json::json;
use uuid::Uuid;

struct SandboxTestEnv {
    root: PathBuf,
    home: PathBuf,
    rd_home: PathBuf,
    work: PathBuf,
    tmp: PathBuf,
    zone2: PathBuf,
}

impl SandboxTestEnv {
    fn new(label: &str) -> Self {
        let base = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let raw_root = base.join(format!("rushdino-srv-sbx-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&raw_root).unwrap();
        let root = canonicalize_path(&raw_root);

        let home = root.join("home");
        let rd_home = root.join("rd_home");
        let work = root.join("work");
        let tmp = root.join("tmp");
        let zone2 = root.join("zone2");

        for dir in [&home, &rd_home, &work, &tmp, &zone2] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(
            rd_home.join("credentials.toml"),
            "api_secret = 'top-secret'\n",
        )
        .unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::write(home.join(".ssh/id_ed25519"), "PRIVATE KEY").unwrap();

        Self {
            root,
            home,
            rd_home,
            work,
            tmp,
            zone2,
        }
    }

    async fn build_app(&self, model: Option<Arc<dyn ModelClient>>) -> (Router, AppState) {
        let store = SessionStore::connect("sqlite::memory:").await.unwrap();
        let mut state = AppState::for_test(store, self.work.clone(), model, TEST_SECRET)
            .await
            .unwrap();
        let cfg = SandboxConfig {
            home_dir: self.home.clone(),
            rushdino_home: self.rd_home.clone(),
            work_dir: self.work.clone(),
            temp_dirs: vec![self.tmp.clone()],
            host_env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HOME".into(), self.home.display().to_string()),
                ("TMPDIR".into(), self.tmp.display().to_string()),
            ],
            section: SandboxSection::default(),
        };
        state.sandbox = Arc::new(Sandbox::new(state.store.pool().clone(), cfg).await.unwrap());
        let app = build_router(state.clone());
        (app, state)
    }
}

impl Drop for SandboxTestEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn grants_api_lifecycle_and_zone0_rejection() {
    let env = SandboxTestEnv::new("grants");
    let (app, _state) = env.build_app(None).await;

    // Zone 0 paths and private/loopback hosts must be rejected (403 Forbidden); full 8-case matrix is in agent sandbox tests.
    let forbidden_cases = [
        (
            "path",
            env.rd_home.join("credentials.toml").display().to_string(),
        ),
        ("host", "127.0.0.1".to_owned()),
    ];
    for (kind, value) in forbidden_cases {
        let (status, body) = send_json(
            &app,
            signed_request(
                Method::POST,
                "/api/security/grants",
                Some(json!({
                    "botId": "main",
                    "kind": kind,
                    "value": value,
                    "reason": "attempt forbidden grant"
                })),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "expected 403 for ({kind}, {value}), got {status}: {body}"
        );
        assert_eq!(body["code"], "sandbox_zone0_forbidden");
    }

    // Invalid grant kind returns 400 Bad Request.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/security/grants",
            Some(json!({
                "botId": "main",
                "kind": "invalid",
                "value": "api.example.com"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Valid Zone 2 path grant: POST -> 201, GET -> listed, DELETE -> 200, second DELETE -> 404.
    let target_dir = env.zone2.join("project-a");
    fs::create_dir_all(&target_dir).unwrap();
    let target_str = target_dir.display().to_string();

    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/security/grants",
            Some(json!({
                "botId": "main",
                "kind": "path",
                "value": target_str,
                "reason": "Operator allowed project-a"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["grant"]["botId"], "main");
    assert_eq!(created["grant"]["kind"], "path");
    assert_eq!(created["grant"]["value"], target_str);
    assert_eq!(created["grant"]["grantedBy"], "operator");
    assert_eq!(created["grant"]["reason"], "Operator allowed project-a");

    let (status, listed) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/grants?bot=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["value"], target_str);

    let mut delete_url = reqwest::Url::parse("http://localhost/api/security/grants").unwrap();
    delete_url
        .query_pairs_mut()
        .append_pair("bot", "main")
        .append_pair("kind", "path")
        .append_pair("value", &target_str);
    let delete_path = format!(
        "{}?{}",
        delete_url.path(),
        delete_url.query().unwrap_or_default()
    );

    let (status, deleted) =
        send_json(&app, signed_request(Method::DELETE, &delete_path, None)).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["removed"], true);

    let (status, _) = send_json(&app, signed_request(Method::DELETE, &delete_path, None)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn pending_approvals_from_write_file_and_web_fetch_resolve_once_always_and_deny() {
    let env = SandboxTestEnv::new("pending");
    let protected_dir = env.zone2.join("notes");
    fs::create_dir_all(&protected_dir).unwrap();
    let target_file = protected_dir.join("draft.txt");
    let creds_file = env.rd_home.join("credentials.toml");

    let model = MockModel::new(vec![
        // Turn 1: bot tries reading Zone 0 creds (hard-denied, never pending) + writing Zone 2 file (pending!)
        tool_chunk(
            "c-read-z0",
            "read_file",
            json!({ "path": creds_file.display().to_string() }),
        ),
        tool_chunk(
            "c-write-z2-1",
            "write_file",
            json!({ "path": target_file.display().to_string(), "content": "v1" }),
        ),
        text_chunk("Please approve access to the notes folder."),
        // Turn 2 (after Allow Once): retry write_file succeeds!
        tool_chunk(
            "c-write-z2-2",
            "write_file",
            json!({ "path": target_file.display().to_string(), "content": "allowed-once" }),
        ),
        text_chunk("Wrote draft.txt using one-shot approval."),
        // Turn 3 (one-shot consumed): write_file hits Zone 2 again and creates a new pending!
        tool_chunk(
            "c-write-z2-3",
            "write_file",
            json!({ "path": target_file.display().to_string(), "content": "needs-always" }),
        ),
        text_chunk("Need approval again."),
        // Turn 4 (after Allow Always): write_file succeeds persistently!
        tool_chunk(
            "c-write-z2-4",
            "write_file",
            json!({ "path": target_file.display().to_string(), "content": "allowed-always" }),
        ),
        text_chunk("Wrote draft.txt using persistent approval."),
        // Turn 5: web_fetch hits Net Zone 0 (never pending) + Net Zone 2 public host (pending!)
        tool_chunk(
            "c-fetch-z0",
            "web_fetch",
            json!({ "url": "http://127.0.0.1:8080/internal" }),
        ),
        tool_chunk(
            "c-fetch-z2",
            "web_fetch",
            json!({ "url": "https://unapproved-api.invalid/v1/status" }),
        ),
        text_chunk("Need host approval for unapproved-api.invalid."),
    ]);
    let (app, state) = env.build_app(Some(model.clone())).await;

    // Turn 1: Zone 0 read denied (no pending), Zone 2 write creates pending path entry.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Write a draft note." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!target_file.exists());

    // Verify NO self-grant or sandbox tool exists in build_core_registry sent to the model.
    let reqs = model.recorded_requests();
    assert!(!reqs.is_empty());
    let tool_names: Vec<&str> = reqs[0]
        .tools
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        tool_names.contains(&"read_file")
            && tool_names.contains(&"write_file")
            && tool_names.contains(&"bash")
            && tool_names.contains(&"web_fetch"),
        "expected built-in tools in registry: {tool_names:?}"
    );
    assert!(
        !tool_names
            .iter()
            .any(|name| name.contains("grant") || name.contains("sandbox")),
        "self-grant or sandbox tool must never be exposed: {tool_names:?}"
    );

    let (status, pending_body) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/pending?bot=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pending_items = pending_body["items"].as_array().unwrap();
    assert_eq!(
        pending_items.len(),
        1,
        "only Zone 2 write should create pending (Zone 0 read must never): {pending_items:?}"
    );
    assert_eq!(pending_items[0]["kind"], "path");
    assert_eq!(
        pending_items[0]["value"],
        protected_dir.display().to_string()
    );
    let pending_id_1 = pending_items[0]["id"].as_str().unwrap().to_owned();

    // Resolve Once.
    let (status, resolved) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/security/pending/{pending_id_1}/resolve"),
            Some(json!({ "decision": "once" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["decision"], "once");
    assert_eq!(resolved["status"], "approved_once");
    assert_eq!(resolved["botId"], "main");
    assert_eq!(resolved["kind"], "path");

    // Turn 2: retry succeeds!
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Try writing the note again." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fs::read_to_string(&target_file).unwrap(), "allowed-once");

    // Turn 3: one-shot was consumed -> blocked again and new pending recorded.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Update the note." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fs::read_to_string(&target_file).unwrap(), "allowed-once");

    let (status, pending_body) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/pending?bot=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pending_id_2 = pending_body["items"][0]["id"].as_str().unwrap().to_owned();

    // Resolve Always -> persists grant.
    let (status, resolved_always) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/security/pending/{pending_id_2}/resolve"),
            Some(json!({ "decision": "always" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resolved_always["status"], "approved_always");

    let (status, grants_body) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/grants?bot=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(grants_body["items"].as_array().unwrap().len(), 1);
    assert_eq!(grants_body["items"][0]["grantedBy"], "operator");

    // Turn 4: write succeeds persistently.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Write it now." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fs::read_to_string(&target_file).unwrap(), "allowed-always");

    // Turn 5: web_fetch Net Zone 0 is never pending; Net Zone 2 creates pending host entry.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Check external status." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, pending_host_body) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/pending?bot=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let host_items = pending_host_body["items"].as_array().unwrap();
    assert_eq!(
        host_items.len(),
        1,
        "only Net Zone 2 public host should create pending: {host_items:?}"
    );
    assert_eq!(host_items[0]["kind"], "host");
    assert_eq!(host_items[0]["value"], "unapproved-api.invalid");
    let pending_host_id = host_items[0]["id"].as_str().unwrap().to_owned();

    // Resolve Deny -> denied, no host grant created.
    let (status, denied) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/security/pending/{pending_host_id}/resolve"),
            Some(json!({ "decision": "deny" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(denied["decision"], "deny");
    assert_eq!(denied["status"], "denied");

    let grants_after_deny = state.sandbox.list_grants(Some("main")).await.unwrap();
    assert!(
        !grants_after_deny
            .iter()
            .any(|g| g.value == "unapproved-api.invalid")
    );
}

#[tokio::test]
async fn git_checkpoint_created_by_write_file_and_restored_over_http() {
    let env = SandboxTestEnv::new("checkpoint");
    let repo = env.work.join("demo-repo");
    fs::create_dir_all(&repo).unwrap();

    run_git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join("app.rs"), "fn main() { println!(\"v1\"); }\n").unwrap();
    run_git(&repo, &["add", "app.rs"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.email=test@rushdino.local",
            "-c",
            "user.name=RushDino Test",
            "commit",
            "-m",
            "init",
        ],
    );
    let head = run_git(&repo, &["rev-parse", "HEAD"]);

    let model = MockModel::new(vec![
        tool_chunk(
            "c-edit",
            "write_file",
            json!({
                "path": repo.join("app.rs").display().to_string(),
                "content": "fn main() { println!(\"bot-edit\"); }\n"
            }),
        ),
        tool_chunk(
            "c-add",
            "write_file",
            json!({
                "path": repo.join("bot_added.txt").display().to_string(),
                "content": "extra\n"
            }),
        ),
        text_chunk("Updated app.rs and added bot_added.txt."),
    ]);
    let (app, _state) = env.build_app(Some(model)).await;

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Update demo-repo." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        fs::read_to_string(repo.join("app.rs")).unwrap(),
        "fn main() { println!(\"bot-edit\"); }\n"
    );
    assert!(repo.join("bot_added.txt").exists());

    // List checkpoints via HTTP.
    let (status, cp_list) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/checkpoints?limit=30", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = cp_list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["botId"], "main");
    assert_eq!(items[0]["repo"], repo.display().to_string());
    assert!(items[0]["restoredAt"].is_null());
    let cp_id = items[0]["id"].as_str().unwrap().to_owned();

    // Restore checkpoint via HTTP (with `{}` body matching Desktop client).
    let (status, restored) = send_json(
        &app,
        signed_request(
            Method::POST,
            &format!("/api/security/checkpoints/{cp_id}/restore"),
            Some(json!({})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{restored}");
    assert_eq!(restored["restored"], json!(["app.rs"]));
    assert_eq!(restored["removed"], json!(["bot_added.txt"]));
    assert!(restored["headNow"].is_null());
    assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]), head);

    // Disk state is restored cleanly.
    assert_eq!(
        fs::read_to_string(repo.join("app.rs")).unwrap(),
        "fn main() { println!(\"v1\"); }\n"
    );
    assert!(!repo.join("bot_added.txt").exists());

    // Checkpoint now reports restoredAt.
    let (status, cp_list_after) = send_json(
        &app,
        signed_request(Method::GET, "/api/security/checkpoints?limit=30", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cp_list_after["items"][0]["restoredAt"].is_string());
}

#[tokio::test]
async fn direct_chat_grants_implicit_git_repo_root_while_background_tasks_do_not() {
    let env = SandboxTestEnv::new("implicit");
    let repo = env.zone2.join("ext-repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    run_git(&repo, &["init", "-b", "main"]);
    let src_file = repo.join("src/lib.rs");
    let sibling_readme = repo.join("README.md");
    fs::write(&src_file, "pub fn hi() {}\n").unwrap();
    run_git(&repo, &["add", "src/lib.rs"]);
    run_git(
        &repo,
        &[
            "-c",
            "user.email=test@rushdino.local",
            "-c",
            "user.name=RushDino Test",
            "commit",
            "-m",
            "initial",
        ],
    );

    let bg_target = repo.join("bg_should_fail.txt");
    let non_direct_target = repo.join("non_direct_should_fail.txt");

    let model = MockModel::new(vec![
        // 1) Direct chat turn: Operator names `src/lib.rs`, bot writes sibling `README.md` -> ALLOWED!
        tool_chunk(
            "c-direct-write",
            "write_file",
            json!({
                "path": sibling_readme.display().to_string(),
                "content": "# Direct chat edit\n"
            }),
        ),
        text_chunk("Updated README.md in ext-repo."),
        // 2) Non-direct turn (`allow_bootstrap: false`, `strict_background: true`) naming same path -> BLOCKED!
        tool_chunk(
            "c-non-direct-write",
            "write_file",
            json!({
                "path": non_direct_target.display().to_string(),
                "content": "should not write\n"
            }),
        ),
        text_chunk("Blocked in non-direct turn."),
        // 3) Background task (`runtime/task.rs`, `strict_background: true`) naming same path -> BLOCKED!
        tool_chunk(
            "c-bg-write",
            "write_file",
            json!({
                "path": bg_target.display().to_string(),
                "content": "should not write from task\n"
            }),
        ),
        text_chunk("Blocked in background task."),
    ]);
    let (app, state) = env.build_app(Some(model)).await;

    // 1) Direct chat turn via /api/chat naming a nested file grants the whole git repo root for that turn.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({
                "message": format!("Please inspect {} and add a README.", src_file.display())
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        fs::read_to_string(&sibling_readme).unwrap(),
        "# Direct chat edit\n"
    );

    // 2) Turn with `allow_bootstrap: false` gets `strict_background: true` (NO implicit grant).
    let strict_ctx = TurnContext {
        final_session_status: "idle",
        allow_bootstrap: false,
        cancel: None,
    };
    let _ = run_turn_with(
        state.clone(),
        "main".into(),
        "strict-session".into(),
        format!("Edit {}", src_file.display()),
        strict_ctx,
    )
    .await
    .unwrap();
    assert!(
        !non_direct_target.exists(),
        "strict_background turn must NOT receive implicit write grants"
    );

    // 3) Background task via TaskDispatcher gets `strict_background: true` (NO implicit grant).
    let (status, created_task) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Try writing zone2 repo",
                "scope": format!("Attempt to write inside {}", src_file.display()),
                "assignedTo": "main"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let task_id = created_task["id"].as_str().unwrap().to_owned();

    start_tasks(state.clone());
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let task = state.tasks.get(&task_id).await.unwrap().unwrap();
        if task.status.as_str() == "done" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "background task did not complete; status={}",
            task.status
        );
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    assert!(
        !bg_target.exists(),
        "background task must NOT receive implicit write grants"
    );

    // Also verify BashTool with TurnSandbox allows non-Zone-0 absolute cwd and blocks Zone 0 cwd.
    let turn = state
        .sandbox
        .for_turn(TurnSandboxRequest {
            run_id: "bash-cwd-check".into(),
            bot_id: "main".into(),
            conversation_id: "conv-bash".into(),
            operator_text: None,
            strict_background: false,
        })
        .await
        .unwrap();
    let bash = BashTool::new(&env.work).with_sandbox(turn);

    let ok_cwd = bash
        .execute(json!({
            "command": "pwd",
            "cwd": env.zone2.display().to_string()
        }))
        .await;
    assert!(!ok_cwd.is_error, "{}", ok_cwd.content);
    assert!(ok_cwd.content.contains(&env.zone2.display().to_string()));

    let denied_cwd = bash
        .execute(json!({
            "command": "ls",
            "cwd": env.home.join(".ssh").display().to_string()
        }))
        .await;
    assert!(denied_cwd.is_error);
    assert!(denied_cwd.content.contains("Zone 0"));
}
