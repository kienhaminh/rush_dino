//! Integration tests for delegation child run lifecycle (H3.1 / H3.2).
//!
//! H3.1: parent abort/cancel puts every `source='tool:delegate'` child in a
//! terminal state. A hard crash (`ServerProcess::crash`) leaves a resumable
//! child with a pending approval running; that approval is neither lost nor
//! duplicated. Unresumable orphans are settled by first-pass reconcile
//! (see `store_recovery_tests`).
//! H3.2: when a delegation ends (success, error, or cancel), processes the
//! delegate opened with `rushdino process start` are dead at the OS within
//! 10s. A project-specialist child's process stops while a parent-owned
//! process stays alive.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::support::{
    free_port,
    server::{open_db, start_server_without_shell_fence, wait_until, ServerProcess},
    signed::Signed,
    tool_llm::{serve_llm, Llm, ToolHarness},
};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

fn is_terminal_run_state(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "aborted")
}

fn rushdino_cli() -> PathBuf {
    let cli = Path::new(env!("CARGO_BIN_EXE_rushdino-server")).with_file_name("rushdino");
    assert!(
        cli.is_file(),
        "build the CLI before running this test: {}",
        cli.display()
    );
    cli
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn os_process_is_alive(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as i32, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

fn kill_os_process(pid: u32) {
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
}

struct LeftoverPids(Vec<u32>);

impl LeftoverPids {
    fn track(&mut self, pid: u32) {
        if !self.0.contains(&pid) {
            self.0.push(pid);
        }
    }
}

impl Drop for LeftoverPids {
    fn drop(&mut self) {
        for pid in self.0.drain(..) {
            if os_process_is_alive(pid) {
                kill_os_process(pid);
            }
        }
    }
}

fn is_terminal_run_state_value(value: &Value) -> bool {
    value.as_str().is_some_and(is_terminal_run_state)
}

async fn create_scout_agent(h: &ToolHarness, system_prompt: &str) {
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Delegation lifecycle test agent",
                "systemPrompt": system_prompt,
                "tools": "read, bash",
                "create": true,
            }),
        )
        .await;
}

async fn query_delegate_child_run(home: &Path, parent_run_id: &str) -> (String, String) {
    let pool = open_db(home).await;
    let row = sqlx::query(
        "SELECT id, state FROM runtime_runs \
         WHERE source = 'tool:delegate' AND parent_run_id = ?1 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(parent_run_id)
    .fetch_one(&pool)
    .await
    .expect("query delegate child run");
    pool.close().await;
    (row.get("id"), row.get("state"))
}

async fn query_run_state(home: &Path, run_id: &str) -> String {
    let pool = open_db(home).await;
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = ?1")
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .expect("query run state");
    pool.close().await;
    state
}

/// Recorded LLM plus a crashable server process on the configured port so the
/// `rushdino` CLI can reach it.
struct RecordedServer {
    home: tempfile::TempDir,
    port: u16,
    secret: String,
    llm: Llm,
    _llm_server: crate::support::signed::OwnedServer,
    cli: PathBuf,
    path_env: String,
}

impl RecordedServer {
    async fn start(secret: &str, acknowledge_tool_work: bool) -> Self {
        let home = tempfile::tempdir().expect("temp home");
        rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
        let (llm, llm_server) = serve_llm().await;
        let port = free_port();
        let mut config =
            AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "recorded".into(),
            name: "recorded".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{}/v1", llm_server.base)),
        }];
        config.agent.acknowledge_tool_work = acknowledge_tool_work;
        config.chat_model_choice = Some(ChatModelChoice {
            profile_id: "recorded".into(),
            model: "gpt-6.1-terra".into(),
        });
        config.knowledge_graph.enabled = false;
        config.host = "127.0.0.1".into();
        config.port = port;
        config
            .save_to_path(&home.path().join("config.toml"))
            .expect("save config");
        let mut credentials = CredentialsConfig {
            api_secret: Some(secret.into()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "recorded".into(),
            ProfileSecrets {
                api_key: Some("test-key".into()),
                ..Default::default()
            },
        );
        credentials
            .save_to_path(&home.path().join("credentials.toml"))
            .expect("save credentials");
        let cli = rushdino_cli();
        let path_env = format!(
            "{}:{}",
            cli.parent().expect("cli dir").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self {
            home,
            port,
            secret: secret.to_owned(),
            llm,
            _llm_server: llm_server,
            cli,
            path_env,
        }
    }

    fn home_path(&self) -> &Path {
        self.home.path()
    }

    async fn boot(&self) -> ServerProcess {
        start_server_without_shell_fence(
            self.home.path(),
            self.port,
            &self.secret,
            &[("PATH", self.path_env.as_str())],
        )
        .await
    }

    fn write_scout(&self, system_prompt: &str) {
        let dir = self.home.path().join("agents");
        std::fs::create_dir_all(&dir).expect("agents dir");
        std::fs::write(
            dir.join("scout.md"),
            format!(
                "---\nname: scout\ndescription: Delegation lifecycle test agent\ntools: bash, read\n---\n\n{system_prompt}\n"
            ),
        )
        .expect("write scout agent");
    }

    async fn dump(&self, api: &Signed, parent_id: &str) -> String {
        let parent = api.get(&format!("/api/runs/{parent_id}")).await;
        let requests = api.get("/api/input-requests").await;
        let processes = api.get("/api/background-processes").await;
        let pool = open_db(self.home.path()).await;
        let child = sqlx::query(
            "SELECT id, state, error FROM runtime_runs WHERE source = 'tool:delegate' AND parent_run_id = ?1 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(parent_id)
        .fetch_optional(&pool)
        .await;
        let child = match child {
            Ok(Some(row)) => format!(
                "id={} state={} error={:?}",
                row.get::<String, _>("id"),
                row.get::<String, _>("state"),
                row.get::<Option<String>, _>("error")
            ),
            Ok(None) => "missing".to_owned(),
            Err(error) => format!("query error: {error}"),
        };
        pool.close().await;
        format!("parent={parent}\nchild={child}\ninput-requests={requests}\nprocesses={processes}")
    }

    async fn post_run(&self, api: &Signed, payload: Value) -> String {
        let (status, run) = api.call(Method::POST, "/api/runs", Some(payload)).await;
        assert!(status.is_success(), "{run}");
        run["id"].as_str().expect("run id").to_string()
    }

    fn process_start_task(&self, name: &str) -> Value {
        let command = format!(
            "{} process start --name {} -- sleep 300",
            shell_quote(&self.cli.to_string_lossy()),
            name
        );
        json!({"steps": [[{"tool": "bash", "args": {"command": command}}]]})
    }
}

fn allow_every_card(api: Signed) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (_, pending) = api.call(Method::GET, "/api/input-requests", None).await;
            for item in pending["items"].as_array().into_iter().flatten() {
                let id = item["requestId"].as_str().unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let _ = api
                    .call(
                        Method::POST,
                        &format!("/api/input-requests/{id}"),
                        Some(json!({
                            "status": "submitted",
                            "values": {"decision": "allow"},
                            "displayedCommand": item["payload"]["approval"]["command"]
                        })),
                    )
                    .await;
            }
        }
    })
}

async fn process_named(api: &Signed, name: &str) -> Option<Value> {
    let body = api.get("/api/background-processes").await;
    body["items"]
        .as_array()?
        .iter()
        .find(|item| item["name"] == name)
        .cloned()
}

async fn wait_for_named_process(
    server: &RecordedServer,
    api: &Signed,
    parent_id: &str,
    name: &str,
    require_alive: bool,
) -> Value {
    for _ in 0..300 {
        if let Some(item) = process_named(api, name).await {
            if let Some(pid) = item["pid"].as_u64() {
                if !require_alive || os_process_is_alive(pid as u32) {
                    return item;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "timed out waiting for background process {name}\n{}",
        server.dump(api, parent_id).await
    );
}

async fn wait_until_os_dead(pid: u32, id: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !os_process_is_alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("process {id} pid {pid} still alive after 10s");
}

async fn stop_process(api: &Signed, id: &str) {
    let _ = api
        .call(
            Method::POST,
            &format!("/api/background-processes/{id}/stop"),
            Some(json!({})),
        )
        .await;
}

#[tokio::test]
async fn child_runs_reach_terminal_state_after_parent_abort_or_restart() {
    // --- Part 1: Parent abort while the delegation child is in flight ---
    let abort_home = tempfile::tempdir().expect("create abort temp home");
    let h = ToolHarness::start(abort_home.path(), |_| {}).await;
    create_scout_agent(&h, "You are Scout abort lifecycle fixture.").await;

    let paused_abort = h
        .llm
        .pause_request_containing("You are Scout abort lifecycle fixture.");

    let abort_message = json!({
        "tool": "delegate",
        "args": {
            "agent_name": "scout",
            "task": "Inspect workspace for abort test"
        }
    })
    .to_string();
    let submitted = h
        .api
        .post(
            "/api/runs",
            json!({
                "conversationId": "desktop",
                "message": abort_message,
            }),
        )
        .await;
    let abort_parent_id = submitted["id"]
        .as_str()
        .expect("abort parent run id")
        .to_string();

    tokio::time::timeout(Duration::from_secs(20), paused_abort.wait_for_request())
        .await
        .expect("active delegate reached provider");

    let (abort_child_id, abort_child_initial_state) =
        query_delegate_child_run(abort_home.path(), &abort_parent_id).await;
    assert_eq!(
        abort_child_initial_state, "running",
        "delegate child run must be running while paused mid-turn"
    );

    h.api
        .post(&format!("/api/runs/{abort_parent_id}/abort"), json!({}))
        .await;

    let wait_parent_body = h
        .api
        .get(&format!(
            "/api/runs/{abort_parent_id}/wait?timeoutMs=3000&requireTerminal=true"
        ))
        .await;
    let abort_parent_state_after_wait = wait_parent_body["state"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();

    let abort_child_state_after_wait = query_run_state(abort_home.path(), &abort_child_id).await;

    paused_abort.release();
    h.stop().await;

    assert!(
        is_terminal_run_state(&abort_parent_state_after_wait),
        "parent run {abort_parent_id} should reach terminal state after abort, got {abort_parent_state_after_wait}"
    );
    assert!(
        is_terminal_run_state(&abort_child_state_after_wait),
        "delegate child run {abort_child_id} should reach terminal state after parent abort, got {abort_child_state_after_wait}"
    );

    // --- Part 2: Hard-crash a live child that holds a pending approval ---
    let recorded = RecordedServer::start("restart-lifecycle-secret", true).await;
    recorded.write_scout("You are Scout restart lifecycle fixture.");
    let mut server = recorded.boot().await;

    let effect = recorded.home_path().join("effects.txt");
    let task = json!({"calls":[{"tool":"bash","args":{"command":format!("echo crash-approval >> {}", shell_quote(&effect.to_string_lossy()))}}]});
    let message = json!({"tool":"delegate","args":{"agent_name":"scout","task":task.to_string()}})
        .to_string();
    let restart_parent_id = recorded
        .post_run(
            &server.api,
            json!({
                "conversationId": "desktop",
                "message": message,
                "profileId": "recorded",
                "model": "gpt-6.1-terra",
            }),
        )
        .await;

    let approval: Value = {
        let mut found = None;
        for _ in 0..300 {
            if let Some(item) = server.api.get("/api/input-requests").await["items"]
                .as_array()
                .and_then(|items| items.first())
                .cloned()
            {
                found = Some(item);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        match found {
            Some(item) => item,
            None => panic!(
                "timed out waiting for pending child approval before crash\n{}",
                recorded.dump(&server.api, &restart_parent_id).await
            ),
        }
    };
    let approval_id = approval["requestId"]
        .as_str()
        .expect("approval request id")
        .to_string();

    let (restart_child_id, restart_child_initial_state) =
        query_delegate_child_run(recorded.home_path(), &restart_parent_id).await;
    assert_eq!(
        restart_child_initial_state, "running",
        "delegate child run must be running before the hard crash"
    );
    let approvals_before = server.api.get("/api/input-requests").await;
    let matching_before = approvals_before["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["requestId"] == approval_id)
        .count();
    assert_eq!(
        matching_before, 1,
        "pre-crash approval must exist once: {approvals_before}"
    );

    server.crash().await;
    let server = recorded.boot().await;

    let restored: Value = wait_until("restored approval after hard crash", || async {
        let parent = server
            .api
            .get(&format!("/api/runs/{restart_parent_id}"))
            .await;
        assert_ne!(
            parent["snapshot"]["state"], "failed",
            "resumable parent must not be failed after hard crash: {parent}"
        );
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|item| item["requestId"] == approval_id)
            .cloned()
    })
    .await;
    assert_eq!(restored["requestId"], approval_id);

    let approvals_after = server.api.get("/api/input-requests").await;
    let matching_after = approvals_after["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["requestId"] == approval_id)
        .count();
    assert_eq!(
        matching_after, 1,
        "approval must be intact and not duplicated after hard crash: {approvals_after}"
    );

    let restart_child_state = query_run_state(recorded.home_path(), &restart_child_id).await;
    assert_eq!(
        restart_child_state, "running",
        "resumable delegate child {restart_child_id} must stay running after hard crash, got {restart_child_state}"
    );

    let approval_path = format!("/api/input-requests/{approval_id}");
    let decision = json!({
        "status": "submitted",
        "values": {"decision": "allow"},
        "displayedCommand": restored["payload"]["approval"]["command"]
    });
    let (first_submit, second_submit) = tokio::join!(
        server
            .api
            .call(Method::POST, &approval_path, Some(decision.clone())),
        server
            .api
            .call(Method::POST, &approval_path, Some(decision))
    );
    assert_ne!(
        first_submit.0.is_success(),
        second_submit.0.is_success(),
        "restored approval must be accepted once"
    );

    wait_until("resumed parent run completion after approval", || async {
        let run = server
            .api
            .get(&format!("/api/runs/{restart_parent_id}"))
            .await;
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    let completed_child_state = query_run_state(recorded.home_path(), &restart_child_id).await;
    assert_eq!(
        completed_child_state, "completed",
        "resumed delegate child {restart_child_id} should complete after approval, got {completed_child_state}"
    );
    assert_eq!(
        std::fs::read_to_string(&effect).expect("read effects.txt after approval"),
        "crash-approval\n"
    );
    server.kill().await;
}

#[tokio::test]
async fn delegate_processes_stop_when_delegation_ends() {
    let mut leftover = LeftoverPids(Vec::new());
    let cli_task = |server: &RecordedServer, name: &str| server.process_start_task(name);

    // --- Success: the delegate starts a process, then the delegation completes ---
    let done = RecordedServer::start("process-done-secret", false).await;
    done.write_scout("You are Scout process success fixture.");
    let done_server = done.boot().await;
    let done_cards = allow_every_card(done_server.api.clone());
    let done_task = cli_task(&done, "delegate-done-sleep");
    let done_parent = done
        .post_run(
            &done_server.api,
            json!({
                "conversationId": "desktop",
                "message": json!({"tool":"delegate","args":{"agent_name":"scout","task":done_task.to_string()}}).to_string(),
                "profileId": "recorded",
                "model": "gpt-6.1-terra",
            }),
        )
        .await;
    let done_proc = wait_for_named_process(
        &done,
        &done_server.api,
        &done_parent,
        "delegate-done-sleep",
        false,
    )
    .await;
    let done_pid = done_proc["pid"].as_u64().expect("done pid") as u32;
    leftover.track(done_pid);
    let done_proc_id = done_proc["id"]
        .as_str()
        .expect("done process id")
        .to_string();
    let done_wait = done_server
        .api
        .get(&format!(
            "/api/runs/{done_parent}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done_wait["state"], "completed", "{done_wait}");
    let (done_child, done_child_state) =
        query_delegate_child_run(done.home_path(), &done_parent).await;
    assert_eq!(done_child_state, "completed", "success child {done_child}");
    wait_until_os_dead(done_pid, &done_proc_id).await;
    stop_process(&done_server.api, &done_proc_id).await;
    done_cards.abort();
    done_server.kill().await;

    // --- Error: fail the child's next provider reply after the process is running ---
    let err = RecordedServer::start("process-error-secret", false).await;
    let err_prompt = "You are Scout process error fixture.";
    err.write_scout(err_prompt);
    let err_server = err.boot().await;
    let err_cards = allow_every_card(err_server.api.clone());
    let paused_err = err.llm.pause_every_request_containing(err_prompt);
    let err_task = cli_task(&err, "delegate-error-sleep");
    let err_parent = err
        .post_run(
            &err_server.api,
            json!({
                "conversationId": "desktop",
                "message": json!({"tool":"delegate","args":{"agent_name":"scout","task":err_task.to_string()}}).to_string(),
                "profileId": "recorded",
                "model": "gpt-6.1-terra",
            }),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(30), paused_err.wait_for_matching(1))
        .await
        .expect("error fixture child reached the provider");
    paused_err.release();
    let err_proc = wait_for_named_process(
        &err,
        &err_server.api,
        &err_parent,
        "delegate-error-sleep",
        true,
    )
    .await;
    let err_pid = err_proc["pid"].as_u64().expect("error pid") as u32;
    leftover.track(err_pid);
    let err_proc_id = err_proc["id"]
        .as_str()
        .expect("error process id")
        .to_string();
    tokio::time::timeout(Duration::from_secs(30), paused_err.wait_for_matching(2))
        .await
        .expect("error fixture follow-up reached the provider");
    *err.llm.rate_limit_system_with.lock().unwrap() = Some(err_prompt.to_owned());
    err.llm
        .fail_next_reply
        .store(true, std::sync::atomic::Ordering::SeqCst);
    paused_err.release();
    paused_err.release_all();
    // Stop holding later retries so a failed provider call can settle.
    let _ = err.llm.pause_request_containing("__no_further_hold__");
    let err_wait = err_server
        .api
        .get(&format!(
            "/api/runs/{err_parent}/wait?timeoutMs=15000&requireTerminal=true"
        ))
        .await;
    if !is_terminal_run_state_value(&err_wait["state"]) {
        panic!(
            "error parent should be terminal, got {err_wait}\n{}",
            err.dump(&err_server.api, &err_parent).await
        );
    }
    let (err_child, err_child_state) = query_delegate_child_run(err.home_path(), &err_parent).await;
    assert_eq!(
        err_child_state, "failed",
        "error child {err_child} should be failed, got {err_child_state}"
    );
    wait_until_os_dead(err_pid, &err_proc_id).await;
    stop_process(&err_server.api, &err_proc_id).await;
    err_cards.abort();
    paused_err.release_all();
    err_server.kill().await;

    // --- Cancel: abort the parent after the delegate-opened process is running ---
    let cancel = RecordedServer::start("process-cancel-secret", false).await;
    let cancel_prompt = "You are Scout process cancel fixture.";
    cancel.write_scout(cancel_prompt);
    let cancel_server = cancel.boot().await;
    let cancel_cards = allow_every_card(cancel_server.api.clone());
    let paused_cancel = cancel.llm.pause_every_request_containing(cancel_prompt);
    let cancel_task = cli_task(&cancel, "delegate-cancel-sleep");
    let cancel_parent = cancel
        .post_run(
            &cancel_server.api,
            json!({
                "conversationId": "desktop",
                "message": json!({"tool":"delegate","args":{"agent_name":"scout","task":cancel_task.to_string()}}).to_string(),
                "profileId": "recorded",
                "model": "gpt-6.1-terra",
            }),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(30), paused_cancel.wait_for_matching(1))
        .await
        .expect("cancel fixture child reached the provider");
    paused_cancel.release();
    let cancel_proc = wait_for_named_process(
        &cancel,
        &cancel_server.api,
        &cancel_parent,
        "delegate-cancel-sleep",
        true,
    )
    .await;
    let cancel_pid = cancel_proc["pid"].as_u64().expect("cancel pid") as u32;
    leftover.track(cancel_pid);
    let cancel_proc_id = cancel_proc["id"]
        .as_str()
        .expect("cancel process id")
        .to_string();
    tokio::time::timeout(Duration::from_secs(30), paused_cancel.wait_for_matching(2))
        .await
        .expect("cancel fixture follow-up reached the provider");
    let (cancel_child, cancel_child_initial) =
        query_delegate_child_run(cancel.home_path(), &cancel_parent).await;
    assert_eq!(cancel_child_initial, "running");
    cancel_server
        .api
        .post(&format!("/api/runs/{cancel_parent}/abort"), json!({}))
        .await;
    paused_cancel.release();
    paused_cancel.release_all();
    let _ = cancel.llm.pause_request_containing("__no_further_hold__");
    let cancel_wait = cancel_server
        .api
        .get(&format!(
            "/api/runs/{cancel_parent}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert!(
        is_terminal_run_state_value(&cancel_wait["state"]),
        "cancelled parent should be terminal, got {cancel_wait}"
    );
    let cancel_child_state = query_run_state(cancel.home_path(), &cancel_child).await;
    assert!(
        is_terminal_run_state(&cancel_child_state),
        "cancelled child {cancel_child} should be terminal, got {cancel_child_state}"
    );
    wait_until_os_dead(cancel_pid, &cancel_proc_id).await;
    stop_process(&cancel_server.api, &cancel_proc_id).await;
    cancel_cards.abort();
    paused_cancel.release_all();
    cancel_server.kill().await;

    // --- Project specialist: child process stops; parent-owned process stays alive ---
    let project = RecordedServer::start("process-project-secret", false).await;
    project.write_scout("You are Scout process project fixture.");
    let project_server = project.boot().await;
    let project_cards = allow_every_card(project_server.api.clone());
    let created_project = project_server
        .api
        .post("/api/projects", json!({"name": "process-lifecycle"}))
        .await;
    let project_id = created_project["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let parent_cmd = format!(
        "{} process start --name parent-owned-sleep -- sleep 300",
        shell_quote(&project.cli.to_string_lossy())
    );
    let child_task = cli_task(&project, "project-child-sleep");
    let project_message = json!({
        "steps": [
            [{"tool": "bash", "args": {"command": parent_cmd}}],
            [{"tool": "delegate", "args": {"agent_name": "scout", "task": child_task.to_string()}}],
        ]
    });
    let project_parent = project
        .post_run(
            &project_server.api,
            json!({
                "conversationId": "desktop",
                "projectId": project_id,
                "message": project_message.to_string(),
                "profileId": "recorded",
                "model": "gpt-6.1-terra",
            }),
        )
        .await;
    let parent_proc = wait_for_named_process(
        &project,
        &project_server.api,
        &project_parent,
        "parent-owned-sleep",
        true,
    )
    .await;
    let parent_pid = parent_proc["pid"].as_u64().expect("parent pid") as u32;
    leftover.track(parent_pid);
    let parent_proc_id = parent_proc["id"]
        .as_str()
        .expect("parent process id")
        .to_string();
    assert_eq!(
        parent_proc["owner"]["run"].as_str(),
        Some(project_parent.as_str()),
        "parent-owned process must belong to the project-delegating parent run: {parent_proc}"
    );
    assert!(
        os_process_is_alive(parent_pid),
        "parent-owned process {parent_proc_id} must be running before the project delegation ends"
    );
    let child_proc = wait_for_named_process(
        &project,
        &project_server.api,
        &project_parent,
        "project-child-sleep",
        false,
    )
    .await;
    let child_pid = child_proc["pid"].as_u64().expect("project child pid") as u32;
    leftover.track(child_pid);
    let child_proc_id = child_proc["id"]
        .as_str()
        .expect("project child process id")
        .to_string();
    let project_wait = project_server
        .api
        .get(&format!(
            "/api/runs/{project_parent}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(project_wait["state"], "completed", "{project_wait}");
    wait_until_os_dead(child_pid, &child_proc_id).await;
    assert!(
        os_process_is_alive(parent_pid),
        "parent-owned process {parent_proc_id} pid {parent_pid} must stay alive after the project-specialist child process stops"
    );
    stop_process(&project_server.api, &child_proc_id).await;
    stop_process(&project_server.api, &parent_proc_id).await;
    let stop_deadline = Instant::now() + Duration::from_secs(10);
    while os_process_is_alive(parent_pid) && Instant::now() < stop_deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if os_process_is_alive(parent_pid) {
        kill_os_process(parent_pid);
    }
    project_cards.abort();
    project_server.kill().await;
}
