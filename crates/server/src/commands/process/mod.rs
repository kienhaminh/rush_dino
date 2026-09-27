//! Confined `exec.process`: the Supervisor backend, persisted executions,
//! their observation, session input and the one stop path every trigger
//! uses.
mod backend;
mod sessions;
mod store;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub use backend::Backend;
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::confinement::{compile, DomainGrant};
use rushdino_supervisor::channel::{CHANNEL_ENV, CHANNEL_FD};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row};
pub use store::ExecutionStore;
pub(crate) use store::{page, Intent, Observation, TERMINAL};
use store::{Recovered, Stale};

/// Why a domain is being stopped; the Supervisor journals the same reason.
pub(crate) mod reason {
    pub const CANCEL: &str = "cancel";
    pub const DEADLINE: &str = "deadline";
    pub const PARENT_ABORT: &str = "parent_abort";
    pub const GRANT_REVOKED: &str = "grant_revoked";
    pub const KILL_SWITCH: &str = "kill_switch";
    pub const APPROVAL_REVOKED: &str = "approval_revoked";
    pub const HOST_LOST: &str = "host_lost";
    pub const VERIFICATION: &str = "verification";
}

use super::TaskBinding;

/// A script's host bridge is a channel the server held; it cannot be
/// reopened, so a worker that outlived its server is stopped.
const HOST_LOST: &str = "the script's host bridge ended with the previous server";
const OBSERVE: Duration = Duration::from_millis(100);
const RESEND_STOP: Duration = Duration::from_secs(1);
const UNREACHABLE_LIMIT: u32 = 50;
pub(crate) const BACKEND: &str = "seatbelt_label";

pub struct ProcessService {
    pub(crate) backend: Backend,
    pub(crate) store: ExecutionStore,
    sessions: sessions::Locks,
    host: std::sync::OnceLock<std::sync::Weak<super::CommandService>>,
}

/// What a script execution runs: immutable source and input artifacts and
/// the limits the worker enforces.
pub(crate) struct ScriptIntent {
    pub source_artifact_id: String,
    pub source_sha256: String,
    pub input_artifact_id: String,
    pub limits: Value,
}

/// A validated launch, ready for intent.
pub(crate) struct Launch {
    pub workspace: PathBuf,
    pub cwd: PathBuf,
    pub relative_cwd: String,
    pub argv: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    pub timeout_ms: u64,
    pub session: bool,
    /// The task's own deadline; the execution never outlives it.
    pub task_deadline: chrono::DateTime<chrono::Utc>,
    /// A script worker runs in its private scratch, not the workspace.
    pub script: Option<ScriptIntent>,
    /// A read-only workspace writable only under these subtrees.
    pub outputs: Option<Vec<PathBuf>>,
}

fn unavailable(detail: impl Into<String>) -> CommandError {
    CommandError::new(
        ErrorCode::SandboxUnavailable,
        "the confined process backend is unavailable",
    )
    .with_details(json!({"backend": "process_supervisor", "reason": detail.into()}))
}

impl ProcessService {
    pub fn new(backend: Backend, store: ExecutionStore) -> Self {
        Self {
            backend,
            store,
            sessions: sessions::Locks::default(),
            host: std::sync::OnceLock::new(),
        }
    }

    /// The command service, once attached.
    pub(crate) fn service(&self) -> Option<Arc<super::CommandService>> {
        self.host.get().and_then(std::sync::Weak::upgrade)
    }

    /// The command service domains call back into through their channel.
    pub(crate) fn attach(&self, host: std::sync::Weak<super::CommandService>) {
        let _ = self.host.set(host);
    }

    /// Settles what a previous server left behind: launched executions are
    /// watched again, and each intent without a receipt is resolved from its
    /// Supervisor's journal. A script is stopped and its pending host calls
    /// are settled from their own receipts. Nothing is launched again.
    pub async fn recover(self: &Arc<Self>) {
        let stale = match self.store.stale().await {
            Ok(stale) => stale,
            Err(error) => {
                tracing::warn!(%error, "execution recovery failed");
                return;
            }
        };
        let scripts: Vec<(String, String)> = stale
            .iter()
            .filter(|s| s.script)
            .map(|s| (s.id.clone(), s.task_id.clone()))
            .collect();
        for stale in stale.iter().filter(|s| s.script && s.launched) {
            if let Err(error) = self
                .store
                .fence(&stale.id, reason::HOST_LOST, Some(HOST_LOST))
                .await
            {
                tracing::warn!(error = %error.message, id = stale.id, "script stop was not requested");
            }
        }
        let intents = stale.into_iter().filter_map(|stale| {
            if stale.launched {
                self.watch(stale.id, stale.task_id);
                None
            } else {
                Some(self.recover_intent(stale))
            }
        });
        futures::future::join_all(intents.collect::<Vec<_>>()).await;
        for (id, task_id) in scripts {
            if let Err(error) = self
                .stop(&task_id, &id, reason::HOST_LOST, Some(HOST_LOST))
                .await
            {
                tracing::warn!(error = %error.message, id, "script stop was not requested");
            }
            self.store.interrupt(&task_id).await;
            if let Err(error) =
                super::scripts::reconcile_calls(self.store.pool(), &id, &task_id).await
            {
                tracing::warn!(%error, id, "script host calls were not reconciled");
            }
        }
    }

    /// An intent whose launch receipt was never persisted. The Supervisor's
    /// record is authoritative; an intact journal older than the intent
    /// without it proves the launch never started.
    async fn recover_intent(self: &Arc<Self>, stale: Stale) {
        let supervisor = self.backend.supervisor(&stale.task_id).await;
        let status = match &supervisor {
            Ok(supervisor) => {
                self.backend
                    .request(supervisor, json!({"type": "status", "execution": stale.id}))
                    .await
            }
            Err(error) => Err(error.clone()),
        };
        match status {
            Ok(status) if status.get("error").is_none() => {
                let helper = self.backend.helper_sha256().unwrap_or_default().to_owned();
                match self
                    .store
                    .record_launch(&stale.id, &status["receipt"], &helper)
                    .await
                {
                    Ok(state) => {
                        self.store
                            .settle_recovered(&stale, Recovered::Launched(&state))
                            .await;
                        if status["receipt"]["launch"]["outcome"] == "launched" {
                            if state == "cancel_requested" {
                                self.deliver_stop(&stale.task_id, &stale.id).await;
                            }
                            self.watch(stale.id, stale.task_id);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(error = %error.message, id = stale.id, "recovered launch not recorded")
                    }
                }
            }
            Ok(missing)
                if missing["error"] == "unknown-execution"
                    && supervisor
                        .as_ref()
                        .is_ok_and(|s| s.journal_covers(stale.created_ms)) =>
            {
                let evidence = json!({
                    "journal": supervisor.as_ref().map(|s| s.hello_reply()["journal"].clone()).unwrap_or_default(),
                    "intentCreatedMs": stale.created_ms,
                    "prepareRecord": null,
                });
                self.store.record_not_launched(&stale.id, &evidence).await;
                self.store
                    .settle_recovered(&stale, Recovered::NotLaunched)
                    .await;
            }
            other => {
                tracing::warn!(?other, id = stale.id, "recovered intent is unverifiable");
                self.store
                    .record_unverifiable(&stale.id, "intent_unverifiable")
                    .await;
                self.store
                    .settle_recovered(&stale, Recovered::Unknown)
                    .await;
                self.store.interrupt(&stale.task_id).await;
            }
        }
    }

    /// Persists intent, then asks the task's Supervisor to prepare and
    /// launch. Returns the execution ID with the launch receipt.
    pub(crate) async fn launch(
        self: &Arc<Self>,
        task: &TaskBinding,
        invocation_id: &str,
        request: (&str, &str),
        workspace_id: &str,
        launch: &Launch,
    ) -> Result<Value, CommandError> {
        let (request_id, digest) = request;
        let supervisor = self
            .backend
            .supervisor(&task.task_id)
            .await
            .map_err(unavailable)?;
        let domain = uuid::Uuid::new_v4().simple().to_string();
        let scratch = scratch_dir(&domain).map_err(unavailable)?;
        let mut read_roots: Vec<PathBuf> = Vec::new();
        for root in &self.backend.config().read_roots {
            if let Ok(root) = root.canonicalize() {
                read_roots.push(root);
            }
        }
        let script = launch.script.is_some();
        let (workspace, cwd) = if script {
            (scratch.clone(), scratch.clone())
        } else {
            (launch.workspace.clone(), launch.cwd.clone())
        };
        let grant = DomainGrant {
            workspace,
            scratch: scratch.clone(),
            read_roots,
            protected: vec![self.backend.root().to_path_buf()],
            outputs: launch.outputs.clone(),
        };
        let policy = compile(&grant).map_err(|error| {
            let _ = std::fs::remove_dir_all(&scratch);
            CommandError::invalid(format!("the workspace cannot be granted: {error}"))
        })?;
        let id = format!("exe_{}", uuid::Uuid::new_v4().simple());
        let session_id = launch
            .session
            .then(|| format!("ses_{}", uuid::Uuid::new_v4().simple()));
        let output_max = self.backend.config().output_max_bytes;
        let requested = chrono::Utc::now()
            + chrono::Duration::milliseconds(i64::try_from(launch.timeout_ms).unwrap_or(i64::MAX));
        let clamped = launch.task_deadline < requested;
        let deadline = requested.min(launch.task_deadline);
        let timeout_ms = if clamped {
            u64::try_from((deadline - chrono::Utc::now()).num_milliseconds())
                .unwrap_or(0)
                .max(1)
        } else {
            launch.timeout_ms
        };
        let deadline_at = deadline.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let admitted = self
            .store
            .admit_intent(
                &Intent {
                    id: &id,
                    task_id: &task.task_id,
                    invocation_id,
                    request_id,
                    workspace_id,
                    argv: &launch.argv,
                    cwd: &launch.relative_cwd,
                    env_names: launch.env.keys().map(String::as_str).collect(),
                    timeout_ms,
                    deadline_at: &deadline_at,
                    output_max,
                    session_id: session_id.as_deref(),
                    script: launch.script.as_ref(),
                },
                self.backend.config().max_active_per_task,
            )
            .await;
        if let Err(error) = admitted {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(error);
        }
        let mut env = launch.env.clone();
        env.insert("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into());
        env.insert("HOME".into(), scratch.join("home").display().to_string());
        env.insert(
            "TMPDIR".into(),
            format!("{}/", scratch.join("tmp").display()),
        );
        if !script {
            env.insert(CHANNEL_ENV.into(), CHANNEL_FD.to_string());
            env.insert(
                "RUSHDINO_TASK_STATE_DIR".into(),
                scratch.join("home").display().to_string(),
            );
        }
        let origin = super::channel::Origin {
            task_id: task.task_id.clone(),
            execution_id: id.clone(),
            script,
        };
        let channel = match super::channel::open(self.host.get().cloned(), origin) {
            Ok(channel) => channel,
            Err(error) => {
                self.store
                    .record_outcome(
                        &id,
                        "failed",
                        &json!({"outcome": "refused", "reason": "task_channel"}),
                    )
                    .await;
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(unavailable(format!("task channel: {error}")));
            }
        };
        let started = self
            .backend
            .start_with_channel(
                &supervisor,
                json!({
                    "type": "start",
                    "execution": id,
                    "digest": digest,
                    "domain": domain,
                    "argv": if script { Vec::new() } else { launch.argv.clone() },
                    "script": script,
                    "cwd": cwd,
                    "env": env,
                    "timeout_ms": timeout_ms,
                    "output_max": output_max,
                    "session": launch.session,
                    "profile": policy.profile,
                    "grant_sha256": policy.grant_sha256,
                }),
                channel,
            )
            .await;
        let helper_sha256 = self.backend.helper_sha256().unwrap_or_default().to_owned();
        let status = match started {
            Ok(status) if status.get("error").is_none() => status,
            Ok(refused) => {
                let reason = refused["error"].as_str().unwrap_or("refused").to_owned();
                self.store
                    .record_outcome(
                        &id,
                        "failed",
                        &json!({"outcome": "refused", "reason": reason}),
                    )
                    .await;
                let _ = std::fs::remove_dir_all(&scratch);
                return Err(unavailable(format!(
                    "{reason}: {}",
                    refused["detail"].as_str().unwrap_or_default()
                )));
            }
            Err(error) => {
                tracing::warn!(%error, id, "launch outcome unknown");
                self.store
                    .record_outcome(
                        &id,
                        "unknown",
                        &json!({"outcome": "unknown", "reason": "supervisor_unreachable"}),
                    )
                    .await;
                return Ok(json!({"executionId": id, "state": "unknown"}));
            }
        };
        let receipt = &status["receipt"];
        let state = self
            .store
            .record_launch(&id, receipt, &helper_sha256)
            .await?;
        let launched = receipt["launch"]["outcome"] == "launched";
        if launched {
            if state == "cancel_requested" {
                self.deliver_stop(&task.task_id, &id).await;
            }
            self.watch(id.clone(), task.task_id.clone());
        } else {
            let _ = std::fs::remove_dir_all(&scratch);
        }
        Ok(json!({
            "executionId": id,
            "kind": if script { "script" } else { "process" },
            "sessionId": session_id,
            "mode": if launch.session { "session" } else { "oneshot" },
            "state": state,
            "launch": receipt["launch"],
            "limits": {
                "timeoutMs": timeout_ms,
                "deadlineAt": deadline_at,
                "clampedToTask": clamped,
                "outputMaxBytes": output_max,
            },
            "receipt": {
                "backend": BACKEND,
                "protocolVersion": receipt["protocol"],
                "domainId": receipt["domain"],
                "bootId": receipt["boot"],
                "policySha256": receipt["policySha256"],
                "grantSha256": receipt["grantSha256"],
                "helperSha256": helper_sha256,
            },
        }))
    }

    /// Polls the Supervisor until the execution settles, repeating a
    /// requested stop the Supervisor has not started; an unreachable
    /// Supervisor leaves it unknown.
    fn watch(self: &Arc<Self>, id: String, task_id: String) {
        let service = self.clone();
        tokio::spawn(async move {
            let mut misses = 0;
            let mut stop_sent: Option<Instant> = None;
            loop {
                tokio::time::sleep(OBSERVE).await;
                let status = match service.backend.supervisor(&task_id).await {
                    Ok(supervisor) => {
                        service
                            .backend
                            .request(&supervisor, json!({"type": "status", "execution": id}))
                            .await
                    }
                    Err(error) => Err(error),
                };
                let status = match status {
                    Ok(status) if status.get("error").is_none() => status,
                    Ok(missing) if missing["error"] == "unknown-execution" => {
                        tracing::warn!(id, "the Supervisor holds no record of the execution");
                        service.store.record_unverifiable(&id, "not_owned").await;
                        service.store.interrupt(&task_id).await;
                        return;
                    }
                    other => {
                        misses += 1;
                        if misses >= UNREACHABLE_LIMIT {
                            tracing::warn!(?other, id, "execution unobservable");
                            service.store.record_unverifiable(&id, "lost").await;
                            service.store.interrupt(&task_id).await;
                            return;
                        }
                        continue;
                    }
                };
                misses = 0;
                let seen = Observation::from_status(&status);
                let (state, _) = match service.store.observe(&id, &seen).await {
                    Ok(stored) => stored,
                    Err(error) => {
                        tracing::warn!(%error, id, "execution observation not recorded");
                        continue;
                    }
                };
                if state == "cancel_requested"
                    && seen.state == "running"
                    && stop_sent.is_none_or(|at| at.elapsed() >= RESEND_STOP)
                {
                    stop_sent = Some(Instant::now());
                    service.deliver_stop(&task_id, &id).await;
                }
                if TERMINAL.contains(&state.as_str()) {
                    if seen.ended.is_some() {
                        service.store.interrupt(&task_id).await;
                    }
                    service.sessions.forget(&id);
                    if let Some(domain) = status["receipt"]["domain"].as_str() {
                        let _ = std::fs::remove_dir_all(scratch_root().join(domain));
                    }
                    return;
                }
            }
        });
    }

    /// Requests a stop of one execution and asks its Supervisor to start
    /// the shared graceful-then-forced stop. Returns whether this call made
    /// the request; a later caller sees the first reason.
    pub(crate) async fn stop(
        &self,
        task_id: &str,
        id: &str,
        reason: &str,
        detail: Option<&str>,
    ) -> Result<bool, CommandError> {
        let fenced = self.store.fence(id, reason, detail).await?;
        if fenced {
            self.deliver_stop(task_id, id).await;
        }
        Ok(fenced)
    }

    /// Requests a stop of every live execution of a task.
    pub(crate) async fn stop_task(&self, task_id: &str, reason: &str) {
        match self.store.fence_task(task_id, reason).await {
            Ok(ids) => {
                for id in ids {
                    self.deliver_stop(task_id, &id).await;
                }
            }
            Err(error) => tracing::error!(%error, task_id, reason, "task stop was not recorded"),
        }
    }

    /// Sends the recorded stop reason to the Supervisor. A queued launch is
    /// stopped by its own launch path once the Supervisor answers; a lost
    /// message is repeated by the watcher.
    async fn deliver_stop(&self, task_id: &str, id: &str) {
        let reason: Option<String> =
            sqlx::query_scalar("SELECT stop_reason FROM command_executions WHERE id = ?")
                .bind(id)
                .fetch_optional(self.store.pool())
                .await
                .ok()
                .flatten();
        let supervisor = match self.backend.supervisor(task_id).await {
            Ok(supervisor) => supervisor,
            Err(error) => {
                tracing::warn!(%error, id, "stop not delivered");
                return;
            }
        };
        let reply = self
            .backend
            .request(
                &supervisor,
                json!({"type": "stop", "execution": id, "reason": reason.unwrap_or_else(|| reason::CANCEL.to_owned())}),
            )
            .await;
        if let Err(error) = reply {
            tracing::warn!(%error, id, "stop not delivered");
        }
    }

    /// The snapshot plus, for a script, its mandatory outcome.
    pub(crate) async fn describe(
        &self,
        row: &SqliteRow,
        offsets: (u64, u64),
        max: Option<u64>,
    ) -> Result<Value, CommandError> {
        let mut snapshot = self.snapshot(row, offsets, max)?;
        if row.get::<String, _>("kind") == "script" {
            snapshot["script"] = super::scripts::outcome(self.store.pool(), row).await?;
        }
        Ok(snapshot)
    }

    /// The snapshot `execution.get` and `execution.wait` return.
    fn snapshot(
        &self,
        row: &SqliteRow,
        offsets: (u64, u64),
        max: Option<u64>,
    ) -> Result<Value, CommandError> {
        let id: String = row.get("id");
        let task_id: String = row.get("task_id");
        let domain: Option<String> = row.get("domain_id");
        let dir = domain.map(|d| self.backend.supervisor_home(&task_id).join("d").join(d));
        let stream = |name: &str, offset: u64| match &dir {
            Some(dir) => page(&dir.join(name), offset, max),
            None if offset == 0 => page(Path::new("/nonexistent/rushdino"), 0, max),
            None => Err(CommandError::invalid("the execution has no output")),
        };
        let exit_code: Option<i64> = row.get("exit_code");
        let exit_signal: Option<i64> = row.get("exit_signal");
        let exit = (exit_code.is_some() || exit_signal.is_some())
            .then(|| json!({"code": exit_code, "signal": exit_signal}));
        let launch: Option<String> = row.get("launch");
        let launch: Value = launch
            .and_then(|l| serde_json::from_str(&l).ok())
            .unwrap_or_else(|| json!({"outcome": "pending"}));
        let argv: Value = serde_json::from_str(&row.get::<String, _>("argv")).unwrap_or_default();
        let mode: String = row.get("mode");
        let session = (mode == "session").then(|| {
            json!({
                "inputSequence": row.get::<i64, _>("input_sequence"),
                "inputBytes": row.get::<i64, _>("input_bytes"),
                "inputClosed": row.get::<bool, _>("input_closed"),
            })
        });
        let requested: Option<String> = row.get("stop_requested_at");
        let evidence: Option<Value> = row
            .get::<Option<String>, _>("stop_evidence")
            .and_then(|e| serde_json::from_str(&e).ok());
        let stop = (requested.is_some() || evidence.is_some()).then(|| {
            json!({
                "requestedAt": requested,
                "reason": row.get::<Option<String>, _>("stop_reason"),
                "detail": row.get::<Option<String>, _>("stop_detail"),
                "evidence": evidence,
            })
        });
        Ok(json!({
            "executionId": id,
            "taskId": task_id,
            "kind": row.get::<String, _>("kind"),
            "mode": mode,
            "sessionId": row.get::<Option<String>, _>("session_id"),
            "session": session,
            "stop": stop,
            "state": row.get::<String, _>("state"),
            "version": row.get::<i64, _>("version"),
            "argv": argv,
            "cwd": row.get::<String, _>("cwd"),
            "launch": launch,
            "exit": exit,
            "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "cleanup": row.get::<Option<String>, _>("cleanup"),
            "outcome": row.get::<Option<String>, _>("outcome"),
            "limits": {
                "timeoutMs": row.get::<i64, _>("timeout_ms"),
                "deadlineAt": row.get::<String, _>("deadline_at"),
                "outputMaxBytes": row.get::<i64, _>("output_max_bytes"),
            },
            "receipt": {
                "backend": BACKEND,
                "domainId": row.get::<Option<String>, _>("domain_id"),
                "bootId": row.get::<Option<String>, _>("supervisor_boot"),
                "policySha256": row.get::<Option<String>, _>("policy_sha256"),
                "grantSha256": row.get::<Option<String>, _>("grant_sha256"),
                "helperSha256": row.get::<Option<String>, _>("helper_sha256"),
            },
            "output": {
                "stdout": stream("stdout", offsets.0)?,
                "stderr": stream("stderr", offsets.1)?,
                "truncated": row.get::<bool, _>("output_truncated"),
            },
        }))
    }

    /// Resolves `workspace_id` in the task's project and a relative `cwd`
    /// that must stay inside it.
    pub(crate) async fn resolve(
        &self,
        task: &TaskBinding,
        workspace_id: &str,
        cwd: Option<&str>,
    ) -> Result<(PathBuf, PathBuf, String), CommandError> {
        let path: Option<String> =
            sqlx::query_scalar("SELECT path FROM project_folders WHERE id = ? AND project_id = ?")
                .bind(workspace_id)
                .bind(&task.project_id)
                .fetch_optional(self.store.pool())
                .await
                .map_err(|error| {
                    tracing::error!(%error, "workspace lookup failed");
                    CommandError::new(ErrorCode::ExecutionFailed, "workspace lookup failed")
                })?;
        let root = path
            .and_then(|p| Path::new(&p).canonicalize().ok())
            .filter(|p| p.is_dir())
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::NotFound,
                    "no workspace with this id belongs to the task's project",
                )
                .with_details(json!({"workspaceId": workspace_id}))
            })?;
        let relative = cwd.unwrap_or("");
        let candidate = Path::new(relative);
        if candidate.is_absolute()
            || candidate
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(CommandError::invalid(
                "cwd must be a relative path inside the workspace",
            ));
        }
        let cwd = root
            .join(candidate)
            .canonicalize()
            .ok()
            .filter(|p| p.starts_with(&root) && p.is_dir())
            .ok_or_else(|| CommandError::invalid("cwd is not a directory inside the workspace"))?;
        Ok((root, cwd, relative.to_owned()))
    }
}

fn scratch_root() -> PathBuf {
    std::env::temp_dir()
        .canonicalize()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("rushdino-domains")
}

/// Per-domain HOME and TMPDIR, outside the runtime home and the workspace.
fn scratch_dir(domain: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = scratch_root().join(domain);
    for sub in ["home", "tmp"] {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir.join(sub))
            .map_err(|e| format!("scratch: {e}"))?;
    }
    Ok(dir)
}
