//! `execution.verify`: the task stops admitting work, its processes are
//! settled, every checked workspace is captured into an immutable snapshot
//! and a read-only copy, and the pinned checks run against that copy. Only
//! complete passing evidence on an unchanged target verifies the task.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_common::commands::{CommandError, Effect, ErrorCode};
use rushdino_security::workspace_fs::{digest, WorkspaceRoot};
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    artifact_store::{Encoding, NewArtifact},
    checks::relative,
    files::fs_error,
    process::{self, reason, TERMINAL},
    tasks::{now, passed, TaskBinding, ADMITTING, MAY_ACT},
    workspace_git::Repo,
    workspace_state::{scan_git, scan_tree, Now},
    CommandService,
};

/// The runtime evaluator every deterministic result is attributed to.
pub(crate) const EVALUATOR: &str = "rushdino.execution.verify/1";
const SETTLE_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);
const RELEASE_POLL: Duration = Duration::from_secs(1);
const EVIDENCE_OUTPUT: u64 = 16 * 1024;

fn store_error(error: impl std::fmt::Display) -> CommandError {
    tracing::error!(%error, "verification persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "verification persistence is unavailable",
    )
}

pub(crate) fn version_conflict(task_id: &str, state: &str, version: i64) -> CommandError {
    CommandError::new(
        ErrorCode::VersionConflict,
        "the task changed since expectedVersion; read its current version and retry",
    )
    .with_details(json!({"taskId": task_id, "state": state, "version": version}))
}

/// Where read-only snapshot copies are built, outside every runtime home.
fn copies_root() -> PathBuf {
    std::env::temp_dir()
        .canonicalize()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("rushdino-verify")
}

/// Why a verification did not verify, or `verified`.
struct Outcome {
    code: &'static str,
    detail: Value,
}

impl Outcome {
    fn new(code: &'static str, detail: Value) -> Self {
        Self { code, detail }
    }
}

struct Snapshot {
    workspace_id: String,
    snapshot_id: String,
    manifest_sha256: String,
    artifact_id: String,
    entries: Vec<Value>,
    outputs: Vec<String>,
    source: PathBuf,
    copy: PathBuf,
}

impl Snapshot {
    fn view(&self) -> Value {
        json!({
            "workspaceId": self.workspace_id,
            "snapshotId": self.snapshot_id,
            "manifestSha256": self.manifest_sha256,
            "manifestArtifactId": self.artifact_id,
            "entries": self.entries.len(),
            "excludedOutputs": self.outputs,
        })
    }
}

/// The current files of a workspace, outputs excluded: manifest entries,
/// or the paths no snapshot can hold.
fn scan(
    root: &WorkspaceRoot,
    path: &Path,
    outputs: &[String],
) -> Result<(Option<String>, BTreeMap<String, Value>), CommandError> {
    let scan = match Repo::at(path) {
        Some(repo) => scan_git(root, &repo)?,
        None => scan_tree(root, BTreeMap::new())?,
    };
    let excluded = |p: &str| {
        outputs
            .iter()
            .any(|o| p == o || p.starts_with(&format!("{o}/")))
    };
    let mut unsupported: Vec<Value> = scan
        .excluded
        .iter()
        .filter(|(p, why)| *why != "protected_path" && !excluded(p))
        .map(|(p, why)| json!({"path": p, "reason": why}))
        .collect();
    let mut entries = BTreeMap::new();
    for (p, state) in &scan.now {
        if excluded(p) {
            continue;
        }
        match state {
            Now::File(file) => {
                entries.insert(
                    p.clone(),
                    json!({"path": p, "sha256": file.digest, "mode": format!("{:o}", file.mode), "size": file.size}),
                );
            }
            Now::Unsupported(why) => unsupported.push(json!({"path": p, "reason": why})),
        }
    }
    if !unsupported.is_empty() {
        return Err(CommandError::new(
            ErrorCode::UnsupportedSnapshot,
            "the workspace holds files a snapshot cannot preserve",
        )
        .with_details(json!({"unsupported": unsupported})));
    }
    Ok((scan.head, entries))
}

fn manifest_sha(entries: &BTreeMap<String, Value>) -> String {
    let list: Vec<&Value> = entries.values().collect();
    digest(json!(list).to_string().as_bytes())
}

/// Copies every manifest file into `copy`, byte-checked against the scan,
/// and creates the output directories.
fn materialize(
    root: &WorkspaceRoot,
    entries: &BTreeMap<String, Value>,
    outputs: &[String],
    copy: &Path,
) -> Result<(), CommandError> {
    use std::os::unix::fs::PermissionsExt;
    let io = |error: std::io::Error| {
        CommandError::new(
            ErrorCode::ExecutionFailed,
            format!("snapshot copy: {error}"),
        )
    };
    std::fs::create_dir_all(copy).map_err(io)?;
    for (path, entry) in entries {
        let read = root
            .read(&root.relative(path).map_err(fs_error)?)
            .map_err(fs_error)?;
        if read.digest != entry["sha256"] {
            return Err(CommandError::new(
                ErrorCode::ContentConflict,
                "the workspace changed while its snapshot was taken",
            )
            .with_details(json!({"path": path})));
        }
        let target = copy.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(&target, &read.bytes).map_err(io)?;
        let mode = if entry["mode"] == "755" { 0o755 } else { 0o644 };
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).map_err(io)?;
    }
    for output in outputs {
        std::fs::create_dir_all(copy.join(output)).map_err(io)?;
    }
    Ok(())
}

impl CommandService {
    /// Runs one admitted verification to its settlement.
    pub(crate) async fn verify_task(self: Arc<Self>, task: TaskBinding, id: String) {
        let row = sqlx::query(
            "SELECT invocation_id, request_id, task_version, created_at FROM command_verifications WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(self.tasks.pool())
        .await;
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                tracing::error!(%error, id, "verification vanished before it ran");
                return;
            }
        };
        let invocation: String = row.get("invocation_id");
        let version: i64 = row.get("task_version");
        let mut snapshots = Vec::new();
        let outcome = match self.evaluate(&task, &id, &invocation, &mut snapshots).await {
            Ok(outcome) => outcome,
            Err(error) => Outcome::new(
                "incomplete",
                json!({"error": {"code": error.code, "message": error.message, "details": error.details}}),
            ),
        };
        let _ = std::fs::remove_dir_all(copies_root().join(&id));
        if let Err(error) = self
            .settle_verification(&task, &id, &row, version, &snapshots, outcome)
            .await
        {
            tracing::error!(error = %error.message, id, "verification was not settled");
        }
    }

    async fn evaluate(
        &self,
        task: &TaskBinding,
        id: &str,
        invocation: &str,
        snapshots: &mut Vec<Snapshot>,
    ) -> Result<Outcome, CommandError> {
        let pool = self.tasks.pool();
        if let Some(outcome) = self.settle_work(task, invocation).await? {
            return Ok(outcome);
        }
        let row = sqlx::query(
            "SELECT checks, checks_sha256, criteria_version FROM command_tasks WHERE id = ?",
        )
        .bind(&task.task_id)
        .fetch_one(pool)
        .await
        .map_err(store_error)?;
        let text: String = row.get("checks");
        let pinned: Option<String> = row.get("checks_sha256");
        let criteria_version: i64 = row.get("criteria_version");
        let checks: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        let Some(pinned) = pinned.filter(|_| !checks.is_empty()) else {
            return Ok(Outcome::new(
                "no_checks",
                json!({"reason": "the task was admitted without deterministic checks"}),
            ));
        };
        if digest(text.as_bytes()) != pinned {
            return Ok(Outcome::new(
                "check_definition_changed",
                json!({"reason": "stored check definitions no longer match their pinned digest"}),
            ));
        }
        let semantic: Vec<&Value> = checks
            .iter()
            .filter(|c| c["evaluator"] == "semantic")
            .collect();
        if !semantic.is_empty() {
            for (seq, check) in semantic.iter().enumerate() {
                self.record_check(id, seq, check, criteria_version, "unavailable")
                    .await?;
            }
            return Ok(Outcome::new(
                "verification_unavailable",
                json!({"reason": "natural-language criteria need the independent Verifier, which is not delivered",
                    "checks": semantic.iter().map(|c| &c["id"]).collect::<Vec<_>>()}),
            ));
        }

        let mut workspaces: Vec<(String, Vec<String>)> = Vec::new();
        for check in &checks {
            let ws = check["workspaceId"].as_str().unwrap_or_default().to_owned();
            let outputs: Vec<String> = check["outputs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o.as_str().map(str::to_owned))
                .collect();
            match workspaces.iter_mut().find(|(w, _)| *w == ws) {
                Some((_, all)) => all.extend(outputs),
                None => workspaces.push((ws, outputs)),
            }
        }
        for (workspace_id, outputs) in workspaces {
            snapshots.push(
                self.capture(task, id, invocation, &workspace_id, outputs)
                    .await?,
            );
        }
        for check in &checks {
            let snapshot = snapshots
                .iter()
                .find(|s| check["workspaceId"] == s.workspace_id.as_str())
                .expect("captured");
            let manifest: BTreeMap<&str, &Value> = snapshot
                .entries
                .iter()
                .map(|e| (e["path"].as_str().unwrap_or_default(), &e["sha256"]))
                .collect();
            for file in check["pinned"].as_array().into_iter().flatten() {
                let path = file["path"].as_str().unwrap_or_default();
                if manifest.get(path) != Some(&&file["sha256"]) {
                    return Ok(Outcome::new(
                        "check_definition_changed",
                        json!({"checkId": check["id"], "path": path, "pinnedSha256": file["sha256"],
                            "snapshotSha256": manifest.get(path)}),
                    ));
                }
            }
        }

        let mut results = Vec::new();
        for (seq, check) in checks.iter().enumerate() {
            let snapshot = snapshots
                .iter()
                .find(|s| check["workspaceId"] == s.workspace_id.as_str())
                .expect("captured");
            let result = self
                .run_check(task, id, invocation, seq, check, criteria_version, snapshot)
                .await?;
            if result == "expired" {
                return Ok(Outcome::new(
                    "expired",
                    json!({"checkId": check["id"], "reason": "the task deadline passed while checking"}),
                ));
            }
            results.push((check["id"].clone(), result));
        }
        let mut after = Vec::new();
        for snapshot in snapshots.iter() {
            let protected = self.runtime.protected_dirs.clone();
            let source = snapshot.source.clone();
            let outputs = snapshot.outputs.clone();
            let now = tokio::task::spawn_blocking(move || {
                let root = WorkspaceRoot::open(&source, &protected).map_err(fs_error)?;
                scan(&root, &source, &outputs).map(|(_, entries)| manifest_sha(&entries))
            })
            .await
            .map_err(|_| store_error("rescan stopped"))?;
            let now = now.ok();
            after.push(json!({
                "workspaceId": snapshot.workspace_id,
                "manifestSha256": now,
                "unchanged": now.as_deref() == Some(snapshot.manifest_sha256.as_str()),
            }));
        }
        sqlx::query("UPDATE command_verifications SET target_after = ? WHERE id = ?")
            .bind(json!(after).to_string())
            .bind(id)
            .execute(pool)
            .await
            .map_err(store_error)?;
        let with = |r: &str| -> Vec<Value> {
            results
                .iter()
                .filter(|(_, result)| *result == r)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let (failed, incomplete) = (with("failed"), with("incomplete"));
        Ok(if !failed.is_empty() {
            Outcome::new(
                "checks_failed",
                json!({"failed": failed, "incomplete": incomplete}),
            )
        } else if !incomplete.is_empty() {
            Outcome::new("incomplete", json!({"incomplete": incomplete}))
        } else if after.iter().any(|a| a["unchanged"] != true) {
            Outcome::new("target_changed", json!({"targetAfter": after}))
        } else {
            Outcome::new("verified", json!({}))
        })
    }

    /// The task's admitted invocations other than `invocation`, except
    /// observations, which change nothing a verification captures.
    async fn unsettled_work(
        &self,
        task: &TaskBinding,
        invocation: &str,
    ) -> Result<Vec<Value>, CommandError> {
        let catalog = self.registry.catalog();
        let rows = sqlx::query(
            "SELECT invocation_id, request_id, command_id, principal, created_at \
             FROM command_invocations WHERE task_id = ? AND state = 'admitted' \
             AND invocation_id != ? ORDER BY created_at",
        )
        .bind(&task.task_id)
        .bind(invocation)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        Ok(rows
            .iter()
            .filter(|row| {
                !catalog
                    .command(&row.get::<String, _>("command_id"))
                    .is_some_and(|contract| contract.effects == [Effect::Observation])
            })
            .map(|row| {
                json!({
                    "invocationId": row.get::<String, _>("invocation_id"),
                    "requestId": row.get::<String, _>("request_id"),
                    "commandId": row.get::<String, _>("command_id"),
                    "principal": row.get::<String, _>("principal"),
                    "admittedAt": row.get::<String, _>("created_at"),
                })
            })
            .collect())
    }

    /// Waits for admissions made before the freeze, then stops every live
    /// execution of the task and waits for confirmed stops.
    async fn settle_work(
        &self,
        task: &TaskBinding,
        invocation: &str,
    ) -> Result<Option<Outcome>, CommandError> {
        let pool = self.tasks.pool();
        let started = Instant::now();
        loop {
            let unsettled = self.unsettled_work(task, invocation).await?;
            if unsettled.is_empty() {
                break;
            }
            if started.elapsed() > SETTLE_WAIT {
                return Ok(Some(Outcome::new(
                    "incomplete",
                    json!({"reason": "admitted_work_unsettled", "invocations": unsettled.len(),
                        "unsettled": unsettled}),
                )));
            }
            tokio::time::sleep(POLL).await;
        }
        self.processes
            .stop_task(&task.task_id, reason::VERIFICATION)
            .await;
        let started = Instant::now();
        loop {
            let unsettled: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM command_executions WHERE task_id = ? AND (state IN ('queued', 'running', \
                 'cancel_requested') OR (state = 'unknown' AND COALESCE(cleanup, '') != 'confirmed_stopped'))",
            )
            .bind(&task.task_id)
            .fetch_all(pool)
            .await
            .map_err(store_error)?;
            if unsettled.is_empty() {
                return Ok(None);
            }
            if started.elapsed() > SETTLE_WAIT {
                return Ok(Some(Outcome::new(
                    "incomplete",
                    json!({"reason": "processes_unsettled", "executions": unsettled}),
                )));
            }
            tokio::time::sleep(POLL).await;
        }
    }

    /// Takes the immutable snapshot of one workspace and its read-only copy.
    async fn capture(
        &self,
        task: &TaskBinding,
        id: &str,
        invocation: &str,
        workspace_id: &str,
        mut outputs: Vec<String>,
    ) -> Result<Snapshot, CommandError> {
        outputs.sort();
        outputs.dedup();
        let path: Option<String> =
            sqlx::query_scalar("SELECT path FROM project_folders WHERE id = ? AND project_id = ?")
                .bind(workspace_id)
                .bind(&task.project_id)
                .fetch_optional(self.tasks.pool())
                .await
                .map_err(store_error)?;
        let source = path
            .and_then(|p| Path::new(&p).canonicalize().ok())
            .ok_or_else(|| super::workspaces::not_found(workspace_id))?;
        let snapshot_id = format!("wss_{}", uuid::Uuid::new_v4().simple());
        let copy = copies_root().join(id).join(workspace_id).join("tree");
        let protected = self.runtime.protected_dirs.clone();
        let (from, to, outs) = (source.clone(), copy.clone(), outputs.clone());
        let (head, entries) = tokio::task::spawn_blocking(move || {
            let root = WorkspaceRoot::open(&from, &protected).map_err(fs_error)?;
            let (head, entries) = scan(&root, &from, &outs)?;
            materialize(&root, &entries, &outs, &to)?;
            Ok::<_, CommandError>((head, entries))
        })
        .await
        .map_err(|_| store_error("snapshot stopped"))??;
        let copy = copy.canonicalize().map_err(store_error)?;
        let manifest_sha256 = manifest_sha(&entries);
        let list: Vec<Value> = entries.into_values().collect();
        let size: u64 = list.iter().filter_map(|e| e["size"].as_u64()).sum();
        let document = json!({
            "snapshotId": snapshot_id,
            "sourceWorkspaceId": workspace_id,
            "headCommit": head,
            "excludedOutputs": outputs,
            "manifestSha256": manifest_sha256,
            "entries": list,
        });
        let text = document.to_string();
        let stored = self
            .artifacts
            .put(NewArtifact {
                task,
                invocation_id: invocation,
                producer: "execution.verify",
                bytes: text.clone().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some("verification snapshot manifest"),
            })
            .await?;
        let artifact_id = stored.row["artifactId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        sqlx::query(
            "INSERT INTO command_workspace_snapshots (id, task_id, project_id, source_workspace_id, \
             head_commit, manifest, manifest_sha256, manifest_artifact_id, entries, size_bytes, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&snapshot_id)
        .bind(&task.task_id)
        .bind(&task.project_id)
        .bind(workspace_id)
        .bind(&head)
        .bind(&text)
        .bind(&manifest_sha256)
        .bind(&artifact_id)
        .bind(list.len() as i64)
        .bind(size as i64)
        .bind(now())
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let snapshot = Snapshot {
            workspace_id: workspace_id.to_owned(),
            snapshot_id,
            manifest_sha256,
            artifact_id,
            entries: list,
            outputs,
            source,
            copy,
        };
        let mut all: Vec<Value> = sqlx::query_scalar::<_, String>(
            "SELECT snapshots FROM command_verifications WHERE id = ?",
        )
        .bind(id)
        .fetch_one(self.tasks.pool())
        .await
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
        all.push(snapshot.view());
        sqlx::query("UPDATE command_verifications SET snapshots = ? WHERE id = ?")
            .bind(json!(all).to_string())
            .bind(id)
            .execute(self.tasks.pool())
            .await
            .map_err(store_error)?;
        Ok(snapshot)
    }

    async fn record_check(
        &self,
        id: &str,
        seq: usize,
        check: &Value,
        criteria_version: i64,
        result: &str,
    ) -> Result<(), CommandError> {
        sqlx::query(
            "INSERT INTO command_verification_checks (verification_id, check_id, seq, criterion, evaluator, \
             criteria_version, command_sha256, workspace_id, result, started_at, finished_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(check["id"].as_str())
        .bind(seq as i64)
        .bind(check["criterion"].as_str())
        .bind(check["evaluator"].as_str())
        .bind(criteria_version)
        .bind(check["commandSha256"].as_str())
        .bind(check["workspaceId"].as_str())
        .bind(result)
        .bind(now())
        .bind((result != "running").then(now))
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        Ok(())
    }

    /// Runs one deterministic check in the snapshot copy and records its
    /// bound result: `passed`, `failed`, `incomplete` or `expired`.
    #[allow(clippy::too_many_arguments)]
    async fn run_check(
        &self,
        task: &TaskBinding,
        id: &str,
        invocation: &str,
        seq: usize,
        check: &Value,
        criteria_version: i64,
        snapshot: &Snapshot,
    ) -> Result<&'static str, CommandError> {
        let check_id = check["id"].as_str().unwrap_or_default();
        self.record_check(id, seq, check, criteria_version, "running")
            .await?;
        let finish = |result: &'static str,
                      detail: Value,
                      exit: Option<i64>,
                      evidence: Option<String>| {
            let pool = self.tasks.pool();
            let snapshot_id = snapshot.snapshot_id.clone();
            let snapshot_sha = snapshot.manifest_sha256.clone();
            async move {
                sqlx::query(
                    "UPDATE command_verification_checks SET result = ?, detail = ?, exit_code = ?, \
                     evidence_artifact_id = ?, snapshot_id = ?, snapshot_sha256 = ?, finished_at = ? \
                     WHERE verification_id = ? AND check_id = ?",
                )
                .bind(result)
                .bind(detail.to_string())
                .bind(exit)
                .bind(evidence)
                .bind(snapshot_id)
                .bind(snapshot_sha)
                .bind(now())
                .bind(id)
                .bind(check_id)
                .execute(pool)
                .await
                .map_err(store_error)?;
                Ok::<_, CommandError>(result)
            }
        };
        let deadline: String =
            sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
                .bind(&task.task_id)
                .fetch_one(self.tasks.pool())
                .await
                .map_err(store_error)?;
        if passed(&deadline) {
            return finish("incomplete", json!({"reason": "deadline"}), None, None)
                .await
                .map(|_| "expired");
        }
        if self.runtime.kill_switch.engaged() {
            return finish("incomplete", json!({"reason": "kill_switch"}), None, None).await;
        }
        let cwd = check["cwd"].as_str().unwrap_or_default();
        let cwd_path = if cwd.is_empty() {
            snapshot.copy.clone()
        } else {
            snapshot.copy.join(relative("cwd", cwd)?)
        };
        if !cwd_path.is_dir() {
            return finish(
                "failed",
                json!({"reason": "cwd_missing", "cwd": cwd}),
                None,
                None,
            )
            .await;
        }
        let outputs: Vec<PathBuf> = check["outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|o| snapshot.copy.join(o))
            .collect();
        let env: BTreeMap<String, String> =
            serde_json::from_value(check["env"].clone()).unwrap_or_default();
        let argv: Vec<String> = serde_json::from_value(check["argv"].clone()).unwrap_or_default();
        let request_id = format!("{id}:{check_id}");
        let task_deadline = chrono::DateTime::parse_from_rfc3339(&deadline)
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let launched = self
            .processes
            .launch(
                task,
                invocation,
                (
                    &request_id,
                    check["commandSha256"].as_str().unwrap_or_default(),
                ),
                &snapshot.workspace_id,
                &process::Launch {
                    workspace: snapshot.copy.clone(),
                    cwd: cwd_path,
                    relative_cwd: cwd.to_owned(),
                    argv,
                    env,
                    timeout_ms: check["timeoutMs"].as_u64().unwrap_or(1),
                    session: false,
                    task_deadline,
                    script: None,
                    outputs: Some(outputs),
                },
            )
            .await;
        let execution = match launched {
            Ok(data) => data["executionId"].as_str().unwrap_or_default().to_owned(),
            Err(error) => {
                return finish(
                    "incomplete",
                    json!({"reason": "launch_failed", "code": error.code, "message": error.message}),
                    None,
                    None,
                )
                .await;
            }
        };
        sqlx::query(
            "UPDATE command_verification_checks SET execution_id = ?, invocation_id = ? \
             WHERE verification_id = ? AND check_id = ?",
        )
        .bind(&execution)
        .bind(invocation)
        .bind(id)
        .bind(check_id)
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let store = &self.processes.store;
        let mut changes = store.subscribe();
        let row = loop {
            let row = store.owned(&execution, &task.task_id).await?;
            if TERMINAL.contains(&row.get::<String, _>("state").as_str()) {
                break row;
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), changes.changed()).await;
        };
        let snapshot_view = self
            .processes
            .describe(&row, (0, 0), Some(EVIDENCE_OUTPUT))
            .await?;
        let evidence = self
            .artifacts
            .put(NewArtifact {
                task,
                invocation_id: invocation,
                producer: "execution.verify",
                bytes: snapshot_view.to_string().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some(&format!("check {check_id} evidence")),
            })
            .await
            .ok()
            .and_then(|stored| stored.row["artifactId"].as_str().map(str::to_owned));
        let state: String = row.get("state");
        let exit: Option<i64> = row.get("exit_code");
        let expected = check["expect"]["exitCode"].as_i64().unwrap_or(0);
        let detail = json!({"state": state, "stopReason": row.get::<Option<String>, _>("stop_reason"),
            "cleanup": row.get::<Option<String>, _>("cleanup")});
        let result = match (state.as_str(), exit) {
            ("expired", _) if passed(&deadline) => "expired",
            ("succeeded" | "failed", Some(code)) if code == expected => "passed",
            ("succeeded" | "failed", Some(_)) => "failed",
            _ => "incomplete",
        };
        let recorded = if result == "expired" {
            "incomplete"
        } else {
            result
        };
        finish(recorded, detail, exit, evidence).await?;
        Ok(result)
    }

    async fn settle_verification(
        &self,
        task: &TaskBinding,
        id: &str,
        row: &sqlx::sqlite::SqliteRow,
        version: i64,
        snapshots: &[Snapshot],
        outcome: Outcome,
    ) -> Result<(), CommandError> {
        let pool = self.tasks.pool();
        let settled_at = now();
        let mut receipt_text = None;
        let mut receipt_sha = None;
        let mut receipt_artifact = None;
        if outcome.code == "verified" {
            let view = self.verification_view(id).await?;
            let receipt = json!({
                "kind": "rushdino.verification-receipt/1",
                "verificationId": id,
                "taskId": task.task_id,
                "projectId": task.project_id,
                "requestId": row.get::<String, _>("request_id"),
                "invocationId": row.get::<String, _>("invocation_id"),
                "taskVersion": version,
                "criteriaVersion": view["criteriaVersion"],
                "checksSha256": view["checksSha256"],
                "evaluator": {
                    "kind": "deterministic",
                    "identity": EVALUATOR,
                    "backend": process::BACKEND,
                    "helperSha256": self.processes.backend.helper_sha256(),
                },
                "snapshots": snapshots.iter().map(Snapshot::view).collect::<Vec<_>>(),
                "checks": view["checks"],
                "targetAfter": view["targetAfter"],
                "startedAt": row.get::<String, _>("created_at"),
                "verifiedAt": settled_at,
            });
            let text = receipt.to_string();
            let stored = self
                .artifacts
                .put(NewArtifact {
                    task,
                    invocation_id: &row.get::<String, _>("invocation_id"),
                    producer: "execution.verify",
                    bytes: text.clone().into_bytes(),
                    mime_type: "application/json",
                    encoding: Encoding::Utf8,
                    display_name: Some("verification receipt"),
                })
                .await?;
            receipt_sha = Some(stored.sha256.clone());
            receipt_artifact = stored.row["artifactId"].as_str().map(str::to_owned);
            receipt_text = Some(text);
        }
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let deadline: String =
            sqlx::query_scalar("SELECT deadline_at FROM command_tasks WHERE id = ?")
                .bind(&task.task_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(store_error)?;
        let outcome = if passed(&deadline) && outcome.code != "expired" {
            Outcome::new(
                "expired",
                json!({"reason": "the task deadline passed", "was": outcome.code}),
            )
        } else {
            outcome
        };
        let next = match outcome.code {
            "verified" => "succeeded",
            "expired" => "expired",
            _ => "awaiting_agent",
        };
        let moved = sqlx::query(
            "UPDATE command_tasks SET state = ?, version = version + 1, updated_at = ? \
             WHERE id = ? AND state = 'verifying' AND version = ?",
        )
        .bind(next)
        .bind(&settled_at)
        .bind(&task.task_id)
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?
        .rows_affected()
            == 1;
        let current: String = sqlx::query_scalar("SELECT state FROM command_tasks WHERE id = ?")
            .bind(&task.task_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(store_error)?;
        let (state, code, detail) = if moved {
            let state = if outcome.code == "verified" {
                "passed"
            } else {
                "failed"
            };
            (state, outcome.code, outcome.detail)
        } else if current == "expired" {
            (
                "failed",
                "expired",
                json!({"reason": "the task deadline passed", "was": outcome.code}),
            )
        } else {
            (
                "failed",
                "task_changed",
                json!({"reason": "the task left verifying before the verification settled", "outcome": outcome.code}),
            )
        };
        let keep = state == "passed";
        sqlx::query(
            "UPDATE command_verification_checks SET result = 'incomplete', finished_at = ? \
             WHERE verification_id = ? AND result = 'running'",
        )
        .bind(&settled_at)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "UPDATE command_verifications SET state = ?, outcome = ?, task_state = ?, detail = ?, \
             receipt = ?, receipt_sha256 = ?, receipt_artifact_id = ?, settled_at = ? \
             WHERE id = ? AND state = 'running'",
        )
        .bind(state)
        .bind(code)
        .bind(&current)
        .bind(detail.to_string())
        .bind(receipt_text.filter(|_| keep))
        .bind(receipt_sha.filter(|_| keep))
        .bind(receipt_artifact.filter(|_| keep))
        .bind(&settled_at)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        if current == "expired" {
            self.processes
                .stop_task(&task.task_id, reason::DEADLINE)
                .await;
        }
        Ok(())
    }

    /// Verifications a previous server left running end as interrupted and
    /// hand their task back to the agent. Their executions stay with
    /// execution recovery: the checks are stopped, never relaunched, and a
    /// read-only copy is removed only once nothing of its task may act.
    pub async fn recover_verifications(self: &Arc<Self>) {
        let pool = self.tasks.pool();
        let running: Vec<(String, String)> = match sqlx::query_as(
            "SELECT id, task_id FROM command_verifications WHERE state = 'running'",
        )
        .fetch_all(pool)
        .await
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::error!(%error, "verification recovery failed");
                return;
            }
        };
        for (id, task_id) in running {
            let settled: Result<(), sqlx::Error> = async {
                let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
                sqlx::query(
                    "UPDATE command_tasks SET state = 'awaiting_agent', version = version + 1, updated_at = ? \
                     WHERE id = ? AND state = 'verifying'",
                )
                .bind(now())
                .bind(&task_id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "UPDATE command_verification_checks SET result = 'incomplete', finished_at = ? \
                     WHERE verification_id = ? AND result = 'running'",
                )
                .bind(now())
                .bind(&id)
                .execute(&mut *tx)
                .await?;
                sqlx::query(
                    "UPDATE command_verifications SET state = 'failed', outcome = 'interrupted', \
                     task_state = (SELECT state FROM command_tasks WHERE id = ?), settled_at = ? \
                     WHERE id = ? AND state = 'running'",
                )
                .bind(&task_id)
                .bind(now())
                .bind(&id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await
            }
            .await;
            if let Err(error) = settled {
                tracing::error!(%error, id, "interrupted verification was not settled");
            }
            self.processes.stop_task(&task_id, reason::HOST_LOST).await;
        }
        let service = self.clone();
        tokio::spawn(async move { service.release_copies().await });
    }

    /// Removes the read-only copies of this runtime's settled verifications
    /// once no process of their task may still act in them.
    async fn release_copies(&self) {
        let Ok(entries) = std::fs::read_dir(copies_root()) else {
            return;
        };
        let mut pending: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .collect();
        while !pending.is_empty() {
            let mut left = Vec::new();
            for id in pending {
                let held: Result<Option<bool>, sqlx::Error> = sqlx::query_scalar(&format!(
                    "SELECT v.state = 'running' OR EXISTS(SELECT 1 FROM command_executions e \
                     WHERE e.task_id = v.task_id AND {MAY_ACT}) FROM command_verifications v WHERE v.id = ?"
                ))
                .bind(&id)
                .fetch_optional(self.tasks.pool())
                .await;
                match held {
                    Ok(None) => {}
                    Ok(Some(false)) => {
                        let _ = std::fs::remove_dir_all(copies_root().join(&id));
                    }
                    Ok(Some(true)) => left.push(id),
                    Err(error) => {
                        tracing::warn!(%error, id, "verification copy release failed");
                        left.push(id);
                    }
                }
            }
            pending = left;
            if !pending.is_empty() {
                tokio::time::sleep(RELEASE_POLL).await;
            }
        }
    }

    /// One verification with its bound check results.
    pub(crate) async fn verification_view(&self, id: &str) -> Result<Value, CommandError> {
        let pool = self.tasks.pool();
        let row = sqlx::query("SELECT * FROM command_verifications WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .map_err(store_error)?;
        let checks = sqlx::query(
            "SELECT * FROM command_verification_checks WHERE verification_id = ? ORDER BY seq",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .map_err(store_error)?;
        let parse = |text: Option<String>| -> Value {
            text.and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(Value::Null)
        };
        let checks: Vec<Value> = checks
            .iter()
            .map(|c| {
                json!({
                    "checkId": c.get::<String, _>("check_id"),
                    "criterion": c.get::<String, _>("criterion"),
                    "evaluator": c.get::<String, _>("evaluator"),
                    "evaluatorIdentity": (c.get::<String, _>("evaluator") == "deterministic").then_some(EVALUATOR),
                    "criteriaVersion": c.get::<i64, _>("criteria_version"),
                    "commandSha256": c.get::<Option<String>, _>("command_sha256"),
                    "workspaceId": c.get::<Option<String>, _>("workspace_id"),
                    "snapshotId": c.get::<Option<String>, _>("snapshot_id"),
                    "snapshotSha256": c.get::<Option<String>, _>("snapshot_sha256"),
                    "executionId": c.get::<Option<String>, _>("execution_id"),
                    "invocationId": c.get::<Option<String>, _>("invocation_id"),
                    "result": c.get::<String, _>("result"),
                    "exitCode": c.get::<Option<i64>, _>("exit_code"),
                    "detail": parse(c.get("detail")),
                    "evidenceArtifactId": c.get::<Option<String>, _>("evidence_artifact_id"),
                    "startedAt": c.get::<String, _>("started_at"),
                    "finishedAt": c.get::<Option<String>, _>("finished_at"),
                })
            })
            .collect();
        Ok(json!({
            "verificationId": id,
            "requestId": row.get::<String, _>("request_id"),
            "invocationId": row.get::<String, _>("invocation_id"),
            "state": row.get::<String, _>("state"),
            "outcome": row.get::<Option<String>, _>("outcome"),
            "taskState": row.get::<Option<String>, _>("task_state"),
            "taskVersion": row.get::<i64, _>("task_version"),
            "criteriaVersion": row.get::<i64, _>("criteria_version"),
            "checksSha256": row.get::<Option<String>, _>("checks_sha256"),
            "snapshots": parse(row.get("snapshots")),
            "targetAfter": parse(row.get("target_after")),
            "checks": checks,
            "detail": parse(row.get("detail")),
            "receipt": parse(row.get("receipt")),
            "receiptSha256": row.get::<Option<String>, _>("receipt_sha256"),
            "receiptArtifactId": row.get::<Option<String>, _>("receipt_artifact_id"),
            "createdAt": row.get::<String, _>("created_at"),
            "settledAt": row.get::<Option<String>, _>("settled_at"),
        }))
    }

    /// The task as an execution: lifecycle, consumption, the latest
    /// verification in full and every earlier one in summary.
    pub(crate) async fn task_view(&self, task_id: &str) -> Result<Value, CommandError> {
        let mut view = self.tasks.snapshot(task_id).await?;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM command_verifications WHERE task_id = ? ORDER BY created_at, rowid",
        )
        .bind(task_id)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(store_error)?;
        let mut history = Vec::new();
        for id in &ids {
            let v = self.verification_view(id).await?;
            history.push(json!({
                "verificationId": v["verificationId"],
                "state": v["state"],
                "outcome": v["outcome"],
                "taskState": v["taskState"],
                "createdAt": v["createdAt"],
                "settledAt": v["settledAt"],
            }));
        }
        view["executionId"] = json!(task_id);
        view["kind"] = json!("task");
        view["verification"] = match ids.last() {
            Some(id) => self.verification_view(id).await?,
            None => Value::Null,
        };
        view["verifications"] = json!(history);
        Ok(view)
    }

    /// Enters `verifying` at `expected` and starts the verification.
    pub(crate) async fn begin_verification(
        &self,
        task: &TaskBinding,
        request_id: &str,
        invocation: &str,
        expected: i64,
    ) -> Result<Value, CommandError> {
        let pool = self.tasks.pool();
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let row = sqlx::query(
            "SELECT state, version, criteria_version, checks_sha256, interrupted_at FROM command_tasks \
             WHERE id = ?",
        )
        .bind(&task.task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        let state: String = row.get("state");
        let current: i64 = row.get("version");
        if !ADMITTING.contains(&state.as_str()) {
            return Err(super::tasks::inactive(&task.task_id, &state));
        }
        if row.get::<Option<String>, _>("interrupted_at").is_some() {
            drop(tx);
            self.tasks.check_continuable(&task.task_id).await?;
            return Err(super::tasks::inactive(&task.task_id, "awaiting_agent"));
        }
        if current != expected {
            return Err(version_conflict(&task.task_id, &state, current));
        }
        let version = current + 1;
        sqlx::query(
            "UPDATE command_tasks SET state = 'verifying', version = ?, updated_at = ? \
             WHERE id = ? AND version = ?",
        )
        .bind(version)
        .bind(now())
        .bind(&task.task_id)
        .bind(current)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        let id = format!("ver_{}", uuid::Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO command_verifications (id, task_id, request_id, invocation_id, task_version, \
             criteria_version, checks_sha256, state, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 'running', ?)",
        )
        .bind(&id)
        .bind(&task.task_id)
        .bind(request_id)
        .bind(invocation)
        .bind(version)
        .bind(row.get::<i64, _>("criteria_version"))
        .bind(row.get::<Option<String>, _>("checks_sha256"))
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;
        Ok(json!({
            "executionId": task.task_id,
            "taskId": task.task_id,
            "verificationId": id,
            "state": "verifying",
            "version": version,
            "checksSha256": row.get::<Option<String>, _>("checks_sha256"),
        }))
    }
}
