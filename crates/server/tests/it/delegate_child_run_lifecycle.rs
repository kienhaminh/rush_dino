//! Integration tests for delegation child run lifecycle (H3.1 / H3.2).
//!
//! Covers:
//! - H3.1: Child runs (`source = 'tool:delegate'`) reach a terminal state
//!   (`completed`, `failed`, or `aborted`) when the parent turn is aborted or
//!   when the server restarts. No child run stays `running` without a process.
//! - H3.2: Background processes opened by a delegate stop within 10 seconds
//!   when the delegation ends.

use std::time::{Duration, Instant};

use crate::support::{
    free_port,
    server::{open_db, start_server},
    tool_llm::ToolHarness,
};
use rushdino_agent::{
    background_processes::State as ProcessState,
    caller::{Caller, PermissionPolicy, Turn},
    engine_background_processes::StartProcess,
};
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::json;
use sqlx::Row;

fn is_terminal_run_state(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "aborted")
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

async fn query_delegate_child_run(home: &std::path::Path, parent_run_id: &str) -> (String, String) {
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

async fn query_run_state(home: &std::path::Path, run_id: &str) -> String {
    let pool = open_db(home).await;
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = ?1")
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .expect("query run state");
    pool.close().await;
    state
}

async fn count_running_delegate_runs(home: &std::path::Path) -> i64 {
    let pool = open_db(home).await;
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_runs WHERE source = 'tool:delegate' AND state = 'running'",
    )
    .fetch_one(&pool)
    .await
    .expect("count running delegate runs");
    pool.close().await;
    count
}

#[tokio::test]
async fn child_runs_reach_terminal_state_after_parent_abort_or_restart() {
    // --- Part 1: Parent abort while delegation child is in flight ---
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

    // Release the paused request before stopping the harness so teardown does not block.
    paused_abort.release();
    h.stop().await;

    // --- Part 2: Server restart with an in-flight delegation child run ---
    let restart_home = tempfile::tempdir().expect("create restart temp home");
    let h_restart = ToolHarness::start(restart_home.path(), |_| {}).await;
    create_scout_agent(&h_restart, "You are Scout restart lifecycle fixture.").await;

    let paused_restart = h_restart
        .llm
        .pause_request_containing("You are Scout restart lifecycle fixture.");

    let restart_message = json!({
        "tool": "delegate",
        "args": {
            "agent_name": "scout",
            "task": "Inspect workspace for restart test"
        }
    })
    .to_string();
    let restart_submitted = h_restart
        .api
        .post(
            "/api/runs",
            json!({
                "conversationId": "desktop",
                "message": restart_message,
            }),
        )
        .await;
    let restart_parent_id = restart_submitted["id"]
        .as_str()
        .expect("restart parent run id")
        .to_string();

    tokio::time::timeout(Duration::from_secs(20), paused_restart.wait_for_request())
        .await
        .expect("active delegate reached provider before restart");

    let (restart_child_id, restart_child_initial_state) =
        query_delegate_child_run(restart_home.path(), &restart_parent_id).await;
    assert_eq!(
        restart_child_initial_state, "running",
        "delegate child run must be running before crash/restart"
    );

    // Snapshot the durable in-flight checkpoint and running states before stopping the in-process
    // harness (`ToolHarness::stop` releases the mock LLM request during shutdown).
    let pool = open_db(restart_home.path()).await;
    let checkpoint_row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT run_id, checkpoint_json, updated_at FROM turn_checkpoints WHERE run_id = ?1",
    )
    .bind(&restart_parent_id)
    .fetch_optional(&pool)
    .await
    .expect("read turn checkpoint before crash");
    pool.close().await;

    h_restart.stop().await;

    // Restore the exact crashed mid-delegation DB state (parent and child `running`, plus the
    // parent's turn_checkpoint if one was persisted) so the rebooted server sees a crashed
    // in-flight delegation.
    let pool = open_db(restart_home.path()).await;
    sqlx::query(
        "UPDATE runtime_runs SET state = 'running', completed_at = NULL, updated_at = datetime('now') \
         WHERE id IN (?1, ?2)",
    )
    .bind(&restart_parent_id)
    .bind(&restart_child_id)
    .execute(&pool)
    .await
    .expect("restore running state for crashed delegation runs");

    if let Some((run_id, checkpoint_json, updated_at)) = checkpoint_row {
        sqlx::query(
            "INSERT OR REPLACE INTO turn_checkpoints (run_id, checkpoint_json, updated_at) \
             VALUES (?1, ?2, ?3)",
        )
        .bind(run_id)
        .bind(checkpoint_json)
        .bind(updated_at)
        .execute(&pool)
        .await
        .expect("restore turn checkpoint for crashed delegation");
    }
    pool.close().await;

    let port = free_port();
    let secret = "restart-lifecycle-secret";
    let mut config =
        AppConfig::load_from_path(&restart_home.path().join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "fixture".into(),
        name: "fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:1/v1".into()),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "fixture".into(),
        model: "fixture".into(),
    });
    config.host = "127.0.0.1".into();
    config.port = port;
    config
        .save_to_path(&restart_home.path().join("config.toml"))
        .expect("save config for restart");
    CredentialsConfig {
        api_secret: Some(secret.into()),
        profiles: [(
            "fixture".into(),
            ProfileSecrets {
                api_key: Some("fixture".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(&restart_home.path().join("credentials.toml"))
    .expect("save credentials for restart");

    let restarted = start_server(restart_home.path(), port, secret).await;

    let restart_child_state = query_run_state(restart_home.path(), &restart_child_id).await;
    let remaining_running_delegates = count_running_delegate_runs(restart_home.path()).await;

    restarted.kill().await;

    assert!(
        is_terminal_run_state(&abort_parent_state_after_wait),
        "parent run {abort_parent_id} should reach terminal state after abort, got {abort_parent_state_after_wait}"
    );
    assert!(
        is_terminal_run_state(&abort_child_state_after_wait),
        "delegate child run {abort_child_id} should reach terminal state after parent abort, got {abort_child_state_after_wait}"
    );
    assert!(
        is_terminal_run_state(&restart_child_state),
        "delegate child run {restart_child_id} should reach terminal state after server restart, got {restart_child_state}"
    );
    assert_eq!(
        remaining_running_delegates, 0,
        "no tool:delegate run may remain in 'running' state without a process after server restart"
    );
}

#[tokio::test]
async fn delegate_processes_stop_when_delegation_ends() {
    let home = tempfile::tempdir().expect("create temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_scout_agent(&h, "You are Scout process lifecycle fixture.").await;

    let paused = h
        .llm
        .pause_request_containing("You are Scout process lifecycle fixture.");

    let message = json!({
        "tool": "delegate",
        "args": {
            "agent_name": "scout",
            "task": "Start background helper and finish"
        }
    })
    .to_string();
    let submitted = h
        .api
        .post(
            "/api/runs",
            json!({
                "conversationId": "desktop",
                "message": message,
            }),
        )
        .await;
    let parent_id = submitted["id"].as_str().expect("parent run id").to_string();

    tokio::time::timeout(Duration::from_secs(20), paused.wait_for_request())
        .await
        .expect("active delegate reached provider");

    let (child_id, child_state) = query_delegate_child_run(home.path(), &parent_id).await;
    assert_eq!(
        child_state, "running",
        "delegate child run must be running before starting delegate background process"
    );

    let child_caller = Caller {
        actor: "scout".to_owned(),
        turn: Turn::Agent,
        conversation: Some("scout".to_owned()),
        session: Some("scout".to_owned()),
        run: Some(child_id.clone()),
        root_conversation: Some("desktop".to_owned()),
        root_run: Some(parent_id.clone()),
        depth: 1,
        workspace: Some(
            home.path()
                .join("agents/scout/workspace")
                .to_string_lossy()
                .into_owned(),
        ),
        permission_policy: PermissionPolicy::FullAccess,
        ..Default::default()
    };

    let engine = h.state.engine().expect("engine available");
    let started_proc = engine
        .start_background_process(
            Some(&child_caller),
            StartProcess {
                operation_id: None,
                name: Some("delegate-bg-sleep".to_owned()),
                command: "sleep 300".to_owned(),
                cwd: None,
                max_lifetime_secs: None,
            },
        )
        .await
        .expect("start background process attributed to delegate child");

    let initial_snapshot = h
        .state
        .runtime
        .background_processes()
        .get(None, &started_proc.id)
        .expect("lookup started delegate background process");
    assert_eq!(
        initial_snapshot.state,
        ProcessState::Running,
        "delegate background process should be running while delegation is in flight"
    );
    let owner = initial_snapshot
        .owner
        .as_ref()
        .expect("delegate background process must have an owner");
    assert_eq!(owner.actor, "scout");
    assert_eq!(owner.conversation.as_deref(), Some("scout"));

    // Let the child delegation and parent run finish cleanly.
    paused.release();

    let wait_parent_body = h
        .api
        .get(&format!(
            "/api/runs/{parent_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(wait_parent_body["state"], "completed");

    let child_final_state = query_run_state(home.path(), &child_id).await;
    assert_eq!(child_final_state, "completed");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut final_proc_state = ProcessState::Running;
    while Instant::now() < deadline {
        let snapshot = h
            .state
            .runtime
            .background_processes()
            .get(None, &started_proc.id)
            .expect("lookup delegate background process after delegation end");
        final_proc_state = snapshot.state;
        if final_proc_state != ProcessState::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Ensure the background sleep process is cleaned up before test exit even when the assertion fails.
    let _ = h
        .state
        .runtime
        .background_processes()
        .stop(None, &started_proc.id)
        .await;
    h.stop().await;

    assert_ne!(
        final_proc_state,
        ProcessState::Running,
        "delegate background process {} must stop within 10s after delegation ends (state remained {:?})",
        started_proc.id,
        final_proc_state
    );
}
