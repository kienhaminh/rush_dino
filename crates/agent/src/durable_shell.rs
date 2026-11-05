//! A detached shell owner keeps CLI continuations alive while the server is replaced.
use crate::{
    caller::Caller,
    seatbelt,
    system_broker::{ShellExecRequest, ShellExecResult, ShellLaunch},
};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[derive(Serialize, Deserialize)]
struct Spec {
    command: String,
    cwd: PathBuf,
    fence: Option<seatbelt::Fence>,
    timeout: u64,
    #[serde(default)]
    generation: i64,
}

pub struct DurableShellStore;
impl DurableShellStore {
    pub async fn checkpoint_for_caller(
        pool: Arc<SqlitePool>,
        caller: &Caller,
    ) -> Result<Option<Value>> {
        let rows = sqlx::query(
            "SELECT caller_json,checkpoint_json FROM durable_shells WHERE state='running'",
        )
        .fetch_all(&*pool)
        .await?;
        for row in rows {
            let saved: Caller = serde_json::from_str(row.get("caller_json")).map_err(invalid)?;
            if saved == *caller {
                return Ok(Some(
                    serde_json::from_str(row.get("checkpoint_json")).map_err(invalid)?,
                ));
            }
        }
        Ok(None)
    }

    pub async fn start(
        pool: Arc<SqlitePool>,
        request: &ShellExecRequest,
        launch: &ShellLaunch,
    ) -> Result<String> {
        let caller = request
            .caller
            .as_ref()
            .ok_or_else(|| AppError::Validation("durable shell requires an agent caller".into()))?;
        let root = caller
            .root_run
            .as_ref()
            .or(caller.run.as_ref())
            .ok_or_else(|| AppError::Validation("durable shell requires a run".into()))?;
        let mut frame = crate::approval_checkpoint::current()
            .ok_or_else(|| AppError::Validation("missing shell continuation".into()))?;
        let id = frame["active_shell"]["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        frame["active_shell"] = json!({"id":id});
        crate::approval_checkpoint::update(frame);
        let checkpoint = crate::approval_checkpoint::snapshot().expect("shell checkpoint scope");
        let token = launch
            .caller_token
            .as_ref()
            .ok_or_else(|| AppError::Validation("missing shell caller token".into()))?;
        let spec = Spec {
            command: request.command.clone(),
            cwd: launch.cwd.clone(),
            fence: launch.fence.clone(),
            timeout: request.timeout_secs,
            generation: sqlx::query_scalar(
                "SELECT COALESCE((SELECT generation FROM kill_switch WHERE singleton=1),0)",
            )
            .fetch_one(&*pool)
            .await?,
        };
        sqlx::query("INSERT INTO durable_shells(id,run_id,caller_json,token_digest,spec_json,checkpoint_json,state,heartbeat) VALUES(?,?,?,?,?,?,'starting',?)")
            .bind(&id).bind(root).bind(serde_json::to_string(caller).map_err(invalid)?).bind(Sha256::digest(token.secret().as_bytes()).to_vec()).bind(serde_json::to_string(&spec).map_err(invalid)?).bind(checkpoint.to_string()).bind(chrono::Utc::now().timestamp_millis()).execute(&*pool).await?;
        let mut command = tokio::process::Command::new(std::env::current_exe()?);
        command
            .arg("--durable-shell-worker")
            .arg(&id)
            .arg(pool.connect_options().get_filename())
            .envs(launch.env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn()?;
        // The worker owns the shell; dropping this wait handle must not kill it on server shutdown.
        tokio::spawn(async move {
            let _ = child.wait().await;
        });
        Ok(id)
    }

    pub async fn wait(pool: Arc<SqlitePool>, id: &str) -> Result<ShellExecResult> {
        loop {
            let row = sqlx::query(
                "SELECT state,result_json,spec_json,heartbeat FROM durable_shells WHERE id=?",
            )
            .bind(id)
            .fetch_one(&*pool)
            .await?;
            if row.get::<String, _>("state") == "done" {
                let value: Value = serde_json::from_str(row.get("result_json")).map_err(invalid)?;
                let spec: Spec = serde_json::from_str(row.get("spec_json")).map_err(invalid)?;
                if let Some(error) = value["error"].as_str() {
                    return Err(AppError::Agent(error.to_owned()));
                }
                return Ok(ShellExecResult {
                    exit_status: value["status"].as_str().unwrap_or("unknown").into(),
                    stdout: value["stdout"].as_str().unwrap_or_default().into(),
                    stderr: value["stderr"].as_str().unwrap_or_default().into(),
                    cwd: spec.cwd,
                    source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
                });
            }
            let heartbeat: i64 = row.get("heartbeat");
            if heartbeat == 0 || chrono::Utc::now().timestamp_millis() - heartbeat > 30000 {
                return Err(AppError::Agent(
                    "durable shell worker stopped; command outcome is unknown".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn restore_tokens(
        pool: Arc<SqlitePool>,
        tokens: &Arc<crate::caller_tokens::CallerTokens>,
    ) -> Result<()> {
        let rows=sqlx::query("SELECT d.id,d.caller_json,d.token_digest FROM durable_shells d JOIN runtime_runs r ON r.id=d.run_id WHERE d.state='running' AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted') AND d.heartbeat > (CAST(strftime('%s','now') AS INTEGER)*1000-30000) AND NOT EXISTS(SELECT 1 FROM kill_switch WHERE engaged=1) AND COALESCE(json_extract(d.spec_json,'$.generation'),0)=COALESCE((SELECT generation FROM kill_switch WHERE singleton=1),0)").fetch_all(&*pool).await?;
        for row in rows {
            let caller: Caller = serde_json::from_str(row.get("caller_json")).map_err(invalid)?;
            let digest: Vec<u8> = row.get("token_digest");
            tokens.restore_digest(&digest, caller)?;
            let id: String = row.get("id");
            let pool = pool.clone();
            let registry = Arc::downgrade(tokens);
            tokio::spawn(async move {
                while let Some(tokens) = registry.upgrade() {
                    let valid = sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM durable_shells d JOIN runtime_runs r ON r.id=d.run_id WHERE d.id=? AND d.state='running' AND r.abort_requested=0 AND r.state NOT IN ('completed','failed','aborted') AND d.heartbeat > (CAST(strftime('%s','now') AS INTEGER)*1000-30000) AND COALESCE(json_extract(d.spec_json,'$.generation'),0)=COALESCE((SELECT generation FROM kill_switch WHERE singleton=1),0) AND NOT EXISTS(SELECT 1 FROM kill_switch WHERE engaged=1))")
                        .bind(&id).fetch_one(&*pool).await.unwrap_or(false);
                    if !valid {
                        tokens.revoke_digest(&digest);
                        break;
                    }
                    drop(tokens);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            });
        }
        Ok(())
    }
}
fn invalid(error: serde_json::Error) -> AppError {
    AppError::Agent(format!("invalid durable shell state: {error}"))
}

#[cfg(test)]
#[path = "durable_shell_tests.rs"]
mod tests;

pub async fn run_worker(id: &str, database: PathBuf) -> Result<()> {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(database)
        .busy_timeout(Duration::from_secs(10));
    let pool = SqlitePool::connect_with(options).await?;
    let changed=sqlx::query("UPDATE durable_shells SET state='running',pid=?,heartbeat=CAST(strftime('%s','now') AS INTEGER)*1000 WHERE id=? AND state='starting'").bind(std::process::id() as i64).bind(id).execute(&pool).await?;
    if changed.rows_affected() != 1 {
        return Err(AppError::Conflict("shell worker already owned".into()));
    }
    let row = sqlx::query("SELECT spec_json,run_id FROM durable_shells WHERE id=?")
        .bind(id)
        .fetch_one(&pool)
        .await?;
    let spec: Spec = serde_json::from_str(row.get("spec_json")).map_err(invalid)?;
    let run: String = row.get("run_id");
    let token = std::env::var(crate::caller_tokens::CALLER_TOKEN_ENV).unwrap_or_default();
    let env = [(
        crate::caller_tokens::CALLER_TOKEN_ENV,
        std::ffi::OsStr::new(&token),
    )];
    let execution = async {
        match &spec.fence {
            Some(fence) => {
                seatbelt::run_fenced(
                    &spec.command,
                    &spec.cwd,
                    fence,
                    &env,
                    Duration::from_secs(365 * 24 * 3600),
                )
                .await
            }
            None => {
                seatbelt::run_unconfined(
                    &spec.command,
                    &spec.cwd,
                    &env,
                    Duration::from_secs(365 * 24 * 3600),
                )
                .await
            }
        }
    };
    tokio::pin!(execution);
    let generation = spec.generation;
    let mut active = Duration::ZERO;
    let mut last = tokio::time::Instant::now();
    let result = loop {
        tokio::select! {
            result=&mut execution => break result.map(|o|json!({"status":o.status,"stdout":crate::caller_tokens::redact(&o.stdout),"stderr":crate::caller_tokens::redact(&o.stderr)})),
            _=tokio::time::sleep(Duration::from_millis(250)) => {
                sqlx::query("UPDATE durable_shells SET heartbeat=? WHERE id=?").bind(chrono::Utc::now().timestamp_millis()).bind(id).execute(&pool).await?;
                let stopped:bool=sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM runtime_runs WHERE id=? AND abort_requested=0 AND state NOT IN ('failed','aborted','completed')) OR EXISTS(SELECT 1 FROM kill_switch WHERE engaged=1 OR generation<>?)").bind(&run).bind(generation).fetch_one(&pool).await?;
                if stopped { break Err(AppError::Agent("shell stopped by run cancellation or kill switch".into())); }
                let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM approval_requests WHERE run_id=? AND state IN ('pending','answered')) OR EXISTS(SELECT 1 FROM approval_checkpoints WHERE run_id=? AND state IN ('pending','answered'))").bind(&run).bind(&run).fetch_one(&pool).await?;
                let now=tokio::time::Instant::now(); if !waiting { active+=now-last; } last=now;
                if active>Duration::from_secs(spec.timeout) { break Err(AppError::Agent("shell_exec timed out".into())); }
            }
        }
    };
    let result = result.unwrap_or_else(|e| json!({"error":e.to_string()}));
    sqlx::query(
        "UPDATE durable_shells SET state='done',result_json=?,checkpoint_json='{}' WHERE id=?",
    )
    .bind(result.to_string())
    .bind(id)
    .execute(&pool)
    .await?;
    Ok(())
}
