//! Real detached workers must serialize effective temp writes, not declared workspaces.
//!
//! Guards cross-process exclusion, cancellation releasing the scope, and workspace-only
//! shells outside temp remaining runnable. Uses the durable worker's persisted launch protocol.
//! Writes `$CARGO_TARGET_TMPDIR/temp_write_scope.json`, including on an exclusion failure.
//! Main's trusted CLI wait and shell-wrapper refusals write `temp_write_run_wait.json` there.
use std::{path::Path, time::Duration};

use rushdino_agent::{
    caller::Caller,
    seatbelt::{self, Fence},
};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use tokio::process::{Child, Command};

use crate::support::server::{open_db, wait_until, write_artifact};

async fn spawn_worker(
    pool: &SqlitePool,
    home: &Path,
    workspace: &Path,
    id: &str,
    command: String,
    workspace_only: bool,
) -> Child {
    let mut fence = Fence::for_workspace(workspace, home, &[]);
    if workspace_only {
        fence.writable = vec![workspace.to_path_buf()];
    }
    let caller = Caller {
        actor: "temp-scope-fixture".into(),
        run: Some(id.into()),
        root_run: Some(id.into()),
        workspace: Some(workspace.display().to_string()),
        workspace_only,
        ..Default::default()
    };
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES(?,'assistant','running','temp write scope','fixture','fixture','now','now')")
        .bind(id).execute(pool).await.unwrap();
    let spec = json!({
        "command": command, "cwd": workspace,
        "fence": fence, "timeout": 45, "generation": 0,
    });
    sqlx::query("INSERT INTO durable_shells(id,run_id,caller_json,token_digest,spec_json,checkpoint_json,state,heartbeat) VALUES(?,?,?,?,?,'{}','starting',?)")
        .bind(id).bind(id).bind(serde_json::to_string(&caller).unwrap())
        .bind(vec![0_u8; 32]).bind(spec.to_string())
        .bind(chrono::Utc::now().timestamp_millis()).execute(pool).await.unwrap();
    let mut worker = Command::new(env!("CARGO_BIN_EXE_rushdino-server-it"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("RUSHDINO_") {
            worker.env_remove(name);
        }
    }
    worker
        .args(["--durable-shell-worker", id])
        .arg(home.join("data.db"))
        .env("RUSHDINO_HOME", home)
        .stdin(std::process::Stdio::null());
    #[cfg(unix)]
    worker.process_group(0);
    // On assertion failure the bounded shell and worker timeout still clean up the child.
    worker.spawn().expect("spawn real durable shell worker")
}

async fn worker_state(pool: &SqlitePool, id: &str) -> Value {
    let row = sqlx::query("SELECT state,pid,heartbeat,result_json FROM durable_shells WHERE id=?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    let result: Option<String> = row.get("result_json");
    json!({
        "state": row.get::<String, _>("state"),
        "pid": row.get::<Option<i64>, _>("pid"),
        "heartbeat": row.get::<i64, _>("heartbeat"),
        "result": result.map(|value| serde_json::from_str::<Value>(&value).unwrap()),
    })
}

async fn finished(pool: &SqlitePool, id: &str, child: &mut Child) -> Value {
    let state = wait_until("durable worker result", || async {
        let state = worker_state(pool, id).await;
        (state["state"] == "done").then_some(state)
    })
    .await;
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .expect("worker exit is bounded")
        .expect("wait for durable worker");
    assert!(status.success(), "{id}: {status}; {state}");
    state
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"))
}

fn bash_envelope(output: &str) -> Option<Value> {
    let (_, stdout) = output.split_once("\nstdout:\n")?;
    let (stdout, _) = stdout.split_once("\nstderr:\n")?;
    serde_json::from_str(stdout.trim()).ok()
}

fn bash_snapshot(output: &str) -> Option<Value> {
    bash_envelope(output)?.get("data")?.get("run").cloned()
}

#[tokio::test]
async fn detached_workers_serialize_implicit_temp_writes_and_release_on_cancel() {
    if seatbelt::shell_fence().is_none() {
        write_artifact(
            "temp_write_scope.json",
            &json!({"skipped": "shell fence unavailable"}),
        );
        return;
    }
    // These declared workspaces deliberately do not belong to any OS temp root.
    let workspaces = tempfile::Builder::new()
        .prefix("rushdino-temp-scope-")
        .tempdir_in(std::env::var_os("HOME").expect("HOME"))
        .unwrap();
    let workspace_a = workspaces.path().join("a");
    let workspace_b = workspaces.path().join("b");
    std::fs::create_dir_all(&workspace_a).unwrap();
    std::fs::create_dir_all(&workspace_b).unwrap();
    let workspace_a = workspace_a.canonicalize().unwrap();
    let workspace_b = workspace_b.canonicalize().unwrap();
    for root in [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into()] {
        if let Ok(root) = root.canonicalize() {
            assert!(!workspace_a.starts_with(&root), "workspace is in temp");
            assert!(!workspace_b.starts_with(&root), "workspace is in temp");
        }
    }
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = open_db(home.path()).await;
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let target = tempfile::tempdir().unwrap();
    let events = target.path().join("events");
    let entered = target.path().join("entered");
    let holder_command = format!(
        "printf 'holder-enter\\n' >> {events}; touch {entered}; sleep 40; \
         printf 'holder-exit\\n' >> {events}",
        events = quoted(&events),
        entered = quoted(&entered),
    );
    let mut holder = spawn_worker(
        &pool,
        home.path(),
        &workspace_a,
        "holder",
        holder_command,
        false,
    )
    .await;
    wait_until("first shell to enter shared temp target", || async {
        entered.exists().then_some(())
    })
    .await;
    let holder_pid = holder.id().unwrap();
    let contender_command = format!("printf 'contender-enter\\n' >> {}", quoted(&events));
    let mut contender = spawn_worker(
        &pool,
        home.path(),
        &workspace_b,
        "contender",
        contender_command,
        false,
    )
    .await;
    let contender_pid = contender.id().unwrap();
    assert_ne!(holder_pid, contender_pid);
    let contender_started = wait_until("second detached worker to claim its launch", || async {
        let state = worker_state(&pool, "contender").await;
        (state["state"] != "starting").then_some(state)
    })
    .await;

    // A real workspace-only shell is a positive progress control while the temp holder waits.
    let control_marker = workspace_b.join("workspace-only");
    let mut control = spawn_worker(
        &pool,
        home.path(),
        &workspace_b,
        "workspace-only",
        format!("printf parallel > {}", quoted(&control_marker)),
        true,
    )
    .await;
    let control_done = finished(&pool, "workspace-only", &mut control).await;

    tokio::time::sleep(Duration::from_secs(1)).await;
    let before_cancel = json!({
        "holder": worker_state(&pool, "holder").await,
        "contender": worker_state(&pool, "contender").await,
        "contenderAtClaim": contender_started,
        "workspaceOnly": control_done,
        "workspaceOnlyOutput": std::fs::read_to_string(&control_marker).ok(),
        "events": std::fs::read_to_string(&events).unwrap(),
        "holderPid": holder_pid, "contenderPid": contender_pid,
        "workspaceA": workspace_a, "workspaceB": workspace_b,
        "runtimeHome": home.path(), "tempTarget": target.path(),
    });
    write_artifact(
        "temp_write_scope.json",
        &json!({"beforeCancel": before_cancel}),
    );

    // Settle and reap both workers even when the exclusion assertion below will fail.
    sqlx::query("UPDATE runtime_runs SET abort_requested=1 WHERE id='holder'")
        .execute(&pool)
        .await
        .unwrap();
    let holder_done = finished(&pool, "holder", &mut holder).await;
    let contender_done = finished(&pool, "contender", &mut contender).await;
    let final_events = std::fs::read_to_string(&events).unwrap();
    write_artifact(
        "temp_write_scope.json",
        &json!({
            "beforeCancel": before_cancel, "holderAfterCancel": holder_done,
            "contenderAfterRelease": contender_done, "events": final_events,
        }),
    );
    assert_eq!(
        before_cancel["workspaceOnly"]["result"]["status"], "exit status: 0",
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["workspaceOnlyOutput"], "parallel",
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["holder"]["state"], "running",
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["contender"]["state"], "running",
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["holder"]["pid"], holder_pid,
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["contender"]["pid"], contender_pid,
        "{before_cancel}"
    );
    assert_eq!(
        before_cancel["events"], "holder-enter\n",
        "temp writers overlapped: {before_cancel}"
    );
    assert!(
        holder_done["result"]["error"]
            .as_str()
            .unwrap()
            .contains("cancellation"),
        "{holder_done}"
    );
    assert_eq!(
        contender_done["result"]["status"], "exit status: 0",
        "{contender_done}"
    );
    assert_eq!(final_events, "holder-enter\ncontender-enter\n");
    pool.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_run_wait_releases_temp_for_target_shell_and_preserves_visibility() {
    use crate::support::tool_llm::ToolHarness;
    use rushdino_agent::{
        project_scope::{self, ProjectScope},
        tools::bash,
    };

    if seatbelt::shell_fence().is_none() {
        write_artifact(
            "temp_write_run_wait.json",
            &json!({"skipped": "shell fence unavailable"}),
        );
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let target_files = tempfile::tempdir().unwrap();
    let effect = target_files.path().join("target-effect");
    let compound_effect = target_files.path().join("compound-effect");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_b, _) = h.create_project("Wait target").await;
    let (_, project_a_session) = h.create_project("Unrelated waiter").await;
    let target_command = format!("printf temp-wait-target-shell > {}", quoted(&effect),);
    let paused = h.llm.pause_request_containing("temp-wait-target-shell");
    let target = h.api.post("/api/runs", json!({
        "conversationId": "desktop", "projectId": project_b,
        "message": json!({"tool": "bash", "args": {"command": target_command, "timeoutSeconds": 10}}).to_string(),
    })).await;
    let target_id = target["id"].as_str().expect("target run id").to_owned();
    tokio::time::timeout(Duration::from_secs(15), paused.wait_for_request())
        .await
        .expect("target reaches its provider barrier");
    write_artifact(
        "temp_write_run_wait.json",
        &json!({"phase": "target paused before bash", "target": target}),
    );
    let wait_command =
        format!("rushdino run wait --id {target_id} --until terminal --timeout-ms 60000");

    let denied = h
        .tool(
            &project_a_session,
            "bash",
            json!({
                "command": wait_command, "timeoutSeconds": 3,
            }),
        )
        .await;
    let invalid = h
        .tool(
            "desktop",
            "bash",
            json!({
                "command": format!("{wait_command} --not-a-wait-flag"), "timeoutSeconds": 3,
            }),
        )
        .await;

    let timeout_started = std::time::Instant::now();
    let deadline_result = tokio::time::timeout(
        Duration::from_secs(8),
        h.tool(
            "desktop",
            "bash",
            json!({"command": wait_command, "timeoutSeconds": 1}),
        ),
    )
    .await
    .expect("direct wait obeys the bash deadline, not the 60-second CLI deadline");
    let deadline_elapsed_ms = timeout_started.elapsed().as_millis();
    let short_wait = h.tool("desktop", "bash", json!({
        "command": format!("rushdino run wait --id {target_id} --until terminal --timeout-ms 50"),
        "timeoutSeconds": 3,
    })).await;
    let short_snapshot = bash_snapshot(&short_wait);

    // The in-process fixture's listener is not the configured server port. Pin the
    // wrapped CLI to this disposable server and home, never the operator's runtime.
    let port = h.api.base.rsplit(':').next().unwrap();
    let endpoint_env = format!(
        "RUSHDINO_HOME={} RUSHDINO_HOST=127.0.0.1 RUSHDINO_PORT={port}",
        quoted(home.path())
    );
    let compound_command = format!(
        "{endpoint_env} {wait_command} && printf bypassed > {}",
        quoted(&compound_effect),
    );
    // Allow CLI process startup under parallel test load, still far below its 60s wait.
    let compound = h
        .tool(
            "desktop",
            "bash",
            json!({
                "command": compound_command, "timeoutSeconds": 10,
            }),
        )
        .await;
    let temp_caller = Caller {
        actor: "workspace-only-waiter".into(),
        project: Some(project_b.clone()),
        workspace: Some(
            target_files
                .path()
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
        ),
        workspace_only: true,
        ..Default::default()
    };
    let mut temp_context = temp_caller.context();
    temp_context.workspace_override = Some(target_files.path().canonicalize().unwrap());
    let bash_tool = h
        .state
        .engine()
        .unwrap()
        .tool_registry()
        .get("bash")
        .unwrap();
    let temp_workspace_compound = project_scope::within(
        Some(ProjectScope::Project(project_b.clone())),
        bash::workspace_only(bash::with_tool_execution_context(
            temp_context.clone(),
            bash_tool.execute(json!({"command": compound_command, "timeoutSeconds": 10})),
        )),
    )
    .await
    .unwrap_or_else(|error| error.to_string());
    let nonblocking = project_scope::within(
        Some(ProjectScope::Project(project_b.clone())),
        bash::workspace_only(bash::with_tool_execution_context(temp_context,
            bash_tool.execute(json!({
                "command": format!("{endpoint_env} rushdino run wait --id {target_id} --until terminal --timeout-ms 0"),
                "timeoutSeconds": 3,
            })),
        )),
    ).await.unwrap_or_else(|error| error.to_string());
    let nonblocking_snapshot = bash_snapshot(&nonblocking);
    let compound_wrote = compound_effect.exists();
    let before_wait = h.api.get(&format!("/api/runs/{target_id}")).await;
    let target_wrote_before_release = effect.exists();

    let waiter = h
        .api
        .post(
            "/api/runs",
            json!({
                "conversationId": "desktop",
                "message": json!({"tool": "bash", "args": {
                    "command": wait_command, "timeoutSeconds": 15,
                }}).to_string(),
            }),
        )
        .await;
    let waiter_id = waiter["id"].as_str().expect("waiter run id").to_owned();
    let waiting = wait_until("Main's bash wait to start", || async {
        let detail = h.api.get(&format!("/api/runs/{waiter_id}")).await;
        detail["events"]
            .as_array()?
            .iter()
            .any(|event| event["eventType"] == "tool_started" && event["toolName"] == "bash")
            .then_some(detail)
    })
    .await;
    // B is still held before its bash call. Give the waiting call an observation
    // window, and record that it never entered ordinary shell admission.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let shell_admissions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM shell_inflight WHERE run_id=?")
            .bind(&waiter_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
    let before_release = h.api.get(&format!("/api/runs/{waiter_id}")).await;
    write_artifact(
        "temp_write_run_wait.json",
        &json!({
            "target": target, "targetBeforeRelease": before_wait,
            "waiterStarted": waiting, "waiterBeforeRelease": before_release,
            "waiterShellAdmissions": shell_admissions, "unauthorizedProject": denied,
            "invalidFlag": invalid, "compoundWait": compound,
            "tempWorkspaceCompoundWait": temp_workspace_compound,
            "directBashDeadline": deadline_result, "deadlineElapsedMs": deadline_elapsed_ms,
            "shortCliWait": short_wait, "shortCliSnapshot": short_snapshot,
            "nonblockingTempWorkspaceWait": nonblocking, "nonblockingSnapshot": nonblocking_snapshot,
        }),
    );
    paused.release();

    let target_path = format!("/api/runs/{target_id}/wait?timeoutMs=10000&requireTerminal=true");
    let waiter_path = format!("/api/runs/{waiter_id}/wait?timeoutMs=10000&requireTerminal=true");
    let (target_done, waiter_done) = tokio::join!(h.api.get(&target_path), h.api.get(&waiter_path));
    let wait_output = {
        let requests = h.requests.lock().unwrap();
        requests.iter().rev().find_map(|request| {
            let messages = request["messages"].as_array()?;
            if !messages.iter().any(|message| {
                message["role"] == "user"
                    && crate::support::text_of(message).contains(&wait_command)
            }) {
                return None;
            }
            messages
                .iter()
                .rev()
                .find(|message| message["role"] == "tool")
                .map(crate::support::text_of)
        })
    };
    let waited_snapshot = wait_output.as_deref().and_then(bash_snapshot);
    let effect_text = std::fs::read_to_string(&effect).ok();
    write_artifact(
        "temp_write_run_wait.json",
        &json!({
            "targetBeforeRelease": before_wait, "waiterBeforeRelease": before_release,
            "waiterShellAdmissions": shell_admissions,
            "targetAfterRelease": target_done, "waiterAfterRelease": waiter_done,
            "waitToolOutput": wait_output, "returnedSnapshot": waited_snapshot,
            "targetEffect": effect_text, "targetWroteBeforeRelease": target_wrote_before_release,
            "unauthorizedProject": denied, "invalidFlag": invalid,
            "compoundWait": compound, "compoundWrote": compound_wrote,
            "tempWorkspaceCompoundWait": temp_workspace_compound,
            "directBashDeadline": deadline_result, "deadlineElapsedMs": deadline_elapsed_ms,
            "shortCliWait": short_wait, "shortCliSnapshot": short_snapshot,
            "nonblockingTempWorkspaceWait": nonblocking, "nonblockingSnapshot": nonblocking_snapshot,
        }),
    );
    // On a dependency regression, stop the wait before stopping B so cleanup
    // does not itself wait for the CLI's 60-second deadline.
    for (id, done) in [(&waiter_id, &waiter_done), (&target_id, &target_done)] {
        if done["state"] != "completed" {
            h.api
                .post(&format!("/api/runs/{id}/abort"), json!({}))
                .await;
        }
    }
    h.stop().await;

    assert!(!target_wrote_before_release);
    assert_eq!(
        before_release["snapshot"]["state"], "running",
        "{before_release}"
    );
    assert_eq!(
        shell_admissions, 0,
        "run wait entered ordinary shell admission"
    );
    assert_eq!(target_done["state"], "completed", "{target_done}");
    assert_eq!(waiter_done["state"], "completed", "{waiter_done}");
    assert_eq!(effect_text.as_deref(), Some("temp-wait-target-shell"));
    let snapshot = waited_snapshot.expect("bash wait returns a JSON run snapshot in stdout");
    assert_eq!(snapshot["id"], target_id, "{snapshot}");
    assert_eq!(snapshot["state"], "completed", "{snapshot}");
    let denied_envelope = bash_envelope(&denied).expect("cross-Project wait returns an envelope");
    assert_eq!(denied_envelope["error"]["code"], "not_found", "{denied}");
    assert!(
        invalid.contains("unexpected argument") && invalid.contains("--not-a-wait-flag"),
        "{invalid}"
    );
    assert!(
        compound.contains("temp-capable shell cannot block"),
        "wrapped wait was not refused by the server: {compound}"
    );
    assert!(
        temp_workspace_compound.contains("temp-capable shell cannot block"),
        "workspace-only temp caller bypassed the HTTP wait guard: {temp_workspace_compound}"
    );
    let deadline_envelope =
        bash_envelope(&deadline_result).expect("bash deadline returns an unknown envelope");
    assert_eq!(deadline_envelope["status"], "unknown", "{deadline_result}");
    assert_eq!(deadline_envelope["data"], Value::Null, "{deadline_result}");
    assert!(deadline_elapsed_ms < 8000, "{deadline_elapsed_ms}");
    let short_snapshot =
        short_snapshot.expect("shorter CLI wait returns a successful JSON snapshot");
    assert_eq!(short_snapshot["id"], target_id, "{short_snapshot}");
    assert_eq!(short_snapshot["state"], "running", "{short_snapshot}");
    assert_eq!(short_snapshot["outcome"], "pending", "{short_snapshot}");
    assert_eq!(
        bash_envelope(&short_wait).unwrap()["status"],
        "accepted",
        "{short_wait}"
    );
    let nonblocking_snapshot =
        nonblocking_snapshot.expect("timeout=0 remains a successful HTTP observation");
    assert_eq!(
        nonblocking_snapshot["id"], target_id,
        "{nonblocking_snapshot}"
    );
    assert_eq!(
        nonblocking_snapshot["state"], "running",
        "{nonblocking_snapshot}"
    );
    assert!(
        !compound_wrote,
        "compound wait bypassed trusted CLI dispatch"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn managed_mutations_get_distinct_batch_identities_with_and_without_approval_recovery() {
    use crate::support::tool_llm::ToolHarness;
    use rushdino_common::config::PermissionPolicy;

    let mut evidence = Vec::new();
    for policy in [PermissionPolicy::Standard, PermissionPolicy::FullAccess] {
        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let h = ToolHarness::start(home.path(), |config| {
            config.security.permission_policy = policy;
        })
        .await;
        let project = h
            .api
            .post(
                "/api/projects",
                json!({
                    "name":"Managed mutation fixture", "path":workspace.path(),
                }),
            )
            .await;
        let project = project["id"].as_str().unwrap();
        let command = format!("rushdino task create --project-id {project} --title 'Independent draft' --request 'Inspect the harness' --criterion 'Findings are recorded'");
        let results = h
            .steps(
                "desktop",
                vec![
                    vec![("bash", json!({"command":command, "timeoutSeconds":10}))],
                    vec![("bash", json!({"command":command, "timeoutSeconds":10}))],
                ],
            )
            .await;
        assert_eq!(results.len(), 2, "{results:?}");
        let envelopes: Vec<_> = results
            .iter()
            .map(|result| {
                let output = result["content"].as_str().unwrap();
                bash_envelope(output).unwrap_or_else(|| panic!("managed JSON result: {output}"))
            })
            .collect();
        for result in &envelopes {
            assert_eq!(result["status"], "succeeded", "{result}");
            assert_eq!(result["replayed"], false, "{result}");
            assert_eq!(result["data"]["version"], 0, "{result}");
        }
        assert_ne!(envelopes[0]["requestId"], envelopes[1]["requestId"]);
        assert_ne!(envelopes[0]["data"]["id"], envelopes[1]["data"]["id"]);
        let tasks = h.api.get("/api/tasks").await;
        assert_eq!(tasks["items"].as_array().unwrap().len(), 2, "{tasks}");
        let shell_admissions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM shell_inflight")
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
        assert_eq!(
            shell_admissions, 0,
            "managed mutation launched a host shell"
        );
        evidence.push(json!({"policy":policy, "commands":envelopes, "tasks":tasks, "shellAdmissions":shell_admissions}));
    }
    write_artifact("managed_command_batches.json", &json!(evidence));
}
