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
    let mut fence = Fence::for_workspace(workspace, home);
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
