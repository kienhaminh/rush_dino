//! `workspace.isolate`: a task-owned copy of a project folder's HEAD plus
//! selected uncommitted changes, with an immutable base manifest. The copy
//! carries no Git metadata; the source checkout is only read.
use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, WorkspaceRoot};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    artifact_store::{reference, Encoding, NewArtifact},
    files::fs_error,
    parse_arguments,
    tasks::{self, now},
    workspace_commands::selections,
    workspace_git::Repo,
    workspace_state::{compare, git_mode, scan_git, Now},
    workspaces::{lookup_failed, resolve, Kind, ISOLATED_PREFIX},
    CommandHandler, Invocation,
};

const BLOB_BATCH: usize = 256;
const MAX_LISTED: usize = 200;

pub(super) struct Isolate;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IsolateArguments {
    workspace_id: String,
    selected_paths: Option<Vec<String>>,
}

enum Source {
    Worktree(String),
    Head(String),
}

struct Planned {
    path: String,
    mode: u32,
    source: Source,
}

struct Plan {
    head: Option<String>,
    entries: Vec<Planned>,
    selected: Vec<String>,
    left_behind: Vec<Value>,
    excluded: Vec<Value>,
}

fn unsupported(details: Value) -> CommandError {
    CommandError::new(
        ErrorCode::UnsupportedSnapshot,
        "the selected changes cannot be preserved in a snapshot; nothing was created",
    )
    .with_details(details)
}

fn plan(
    root: &WorkspaceRoot,
    repo: &Repo,
    selected: Option<Vec<String>>,
) -> Result<Plan, CommandError> {
    let scan = scan_git(root, repo)?;
    let changes = compare(&scan);
    if let Some(selected) = &selected {
        if let Some(missing) = selected
            .iter()
            .find(|s| !changes.iter().any(|c| c.under(std::slice::from_ref(s))))
        {
            return Err(CommandError::invalid(format!(
                "selectedPaths entry {missing} matches no uncommitted change"
            ))
            .with_details(json!({"path": missing})));
        }
    }
    let chosen = |path: &str| {
        selected.as_ref().is_none_or(|s| {
            s.iter()
                .any(|s| path == s || path.starts_with(&format!("{s}/")))
        })
    };
    let mut problems: Vec<Value> = changes
        .iter()
        .filter(|c| chosen(&c.path) && !c.supported())
        .map(|c| json!({"path": c.path, "change": c.kind, "reason": c.reason}))
        .collect();
    problems.extend(
        scan.excluded
            .iter()
            .filter(|(_, reason)| *reason != "protected_path")
            .map(|(path, reason)| json!({"path": path, "change": "unchanged", "reason": reason})),
    );
    if !problems.is_empty() {
        problems.sort_by_key(|p| p["path"].as_str().unwrap_or_default().to_owned());
        let total = problems.len();
        problems.truncate(MAX_LISTED);
        return Err(unsupported(json!({
            "reason": "unsupported_changes",
            "unsupported": problems,
            "total": total,
            "truncated": total > MAX_LISTED,
        })));
    }
    let mut out = Plan {
        head: scan.head.clone(),
        entries: Vec::new(),
        selected: Vec::new(),
        left_behind: Vec::new(),
        excluded: scan
            .excluded
            .iter()
            .map(|(path, reason)| json!({"path": path, "reason": reason}))
            .collect(),
    };
    let mut changed = std::collections::BTreeSet::new();
    for change in &changes {
        changed.insert(change.path.clone());
        if chosen(&change.path) {
            out.selected.push(change.path.clone());
            if let Some(Now::File(file)) = &change.now {
                out.entries.push(Planned {
                    path: change.path.clone(),
                    mode: file.mode,
                    source: Source::Worktree(file.digest.clone()),
                });
            }
        } else {
            out.left_behind
                .push(json!({"path": change.path, "change": change.kind, "reason": change.reason}));
            if let Some(base) = &change.base {
                out.entries.push(Planned {
                    path: change.path.clone(),
                    mode: base.mode,
                    source: Source::Head(base.oid.clone().unwrap_or_default()),
                });
            }
        }
    }
    for (path, base) in &scan.base {
        if changed.contains(path) {
            continue;
        }
        let source = match scan.now.get(path) {
            Some(Now::File(file)) => Source::Worktree(file.digest.clone()),
            _ => Source::Head(base.oid.clone().unwrap_or_default()),
        };
        out.entries.push(Planned {
            path: path.clone(),
            mode: base.mode,
            source,
        });
    }
    out.entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn io_error(error: std::io::Error) -> CommandError {
    tracing::error!(%error, "isolated workspace write failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "the isolated workspace could not be written",
    )
}

fn write_new(path: &Path, bytes: &[u8], mode: u32) -> Result<(), CommandError> {
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)
            .map_err(io_error)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))
        .map_err(io_error)
}

/// Copies every planned entry, verifying worktree bytes against the scan.
fn materialize(
    root: &WorkspaceRoot,
    repo: &Repo,
    plan: &Plan,
    tree: &Path,
    store: &Path,
) -> Result<Vec<Value>, CommandError> {
    let mut manifest = Vec::with_capacity(plan.entries.len());
    let mut store_one = |entry: &Planned, bytes: Vec<u8>, source: &str, oid: Option<&str>| {
        let sha = digest(&bytes);
        write_new(&tree.join(&entry.path), &bytes, entry.mode)?;
        let blob = store.join(&sha);
        if !blob.exists() {
            write_new(&blob, &bytes, 0o444)?;
        }
        manifest.push(json!({
            "path": entry.path,
            "mode": git_mode(entry.mode),
            "digest": sha,
            "size": bytes.len(),
            "source": source,
            "oid": oid,
        }));
        Ok::<(), CommandError>(())
    };
    let heads: Vec<&Planned> = plan
        .entries
        .iter()
        .filter(|e| matches!(e.source, Source::Head(_)))
        .collect();
    for batch in heads.chunks(BLOB_BATCH) {
        let oids: Vec<String> = batch
            .iter()
            .map(|e| match &e.source {
                Source::Head(oid) => oid.clone(),
                Source::Worktree(_) => unreachable!(),
            })
            .collect();
        let blobs = repo.blobs(&oids, rushdino_security::workspace_fs::MAX_FILE_BYTES)?;
        for ((entry, oid), bytes) in batch.iter().zip(&oids).zip(blobs) {
            store_one(entry, bytes, "head", Some(oid))?;
        }
    }
    for entry in &plan.entries {
        let Source::Worktree(expected) = &entry.source else {
            continue;
        };
        let read = root
            .relative(&entry.path)
            .and_then(|rel| root.read(&rel))
            .map_err(fs_error)?;
        if read.digest != *expected {
            return Err(CommandError::new(
                ErrorCode::ContentConflict,
                "a file changed while it was being isolated; nothing was created",
            )
            .with_details(json!({"path": entry.path})));
        }
        store_one(entry, read.bytes, "worktree", None)?;
    }
    manifest.sort_by_key(|e| e["path"].as_str().unwrap_or_default().to_owned());
    Ok(manifest)
}

/// Removes a partially created workspace directory.
struct Cleanup(Option<PathBuf>);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            if let Err(error) = std::fs::remove_dir_all(&dir) {
                tracing::warn!(%error, dir = %dir.display(), "isolated workspace cleanup failed");
            }
        }
    }
}

#[async_trait]
impl CommandHandler for Isolate {
    fn command_id(&self) -> &'static str {
        "workspace.isolate"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        data["manifestArtifact"]
            .is_object()
            .then(|| data["manifestArtifact"].clone())
            .into_iter()
            .collect()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: IsolateArguments = parse_arguments(arguments)?;
        let target = resolve(call, &arguments.workspace_id).await?;
        if !matches!(target.kind, Kind::Folder) {
            return Err(CommandError::invalid(
                "isolate a project folder; this workspace is already isolated",
            ));
        }
        let invocation = call.invocation_id.ok_or_else(|| {
            CommandError::new(ErrorCode::ExecutionFailed, "the isolation was not recorded")
        })?;
        let task = target.task.clone();
        let workspace_id = format!("{ISOLATED_PREFIX}{}", uuid::Uuid::new_v4().simple());
        let snapshot_id = format!("wss_{}", uuid::Uuid::new_v4().simple());
        let dir = call.runtime.workspaces_dir.join(&workspace_id);
        let protected = call.runtime.protected_dirs.clone();
        let workspaces_dir = call.runtime.workspaces_dir.clone();
        let pool = call.tasks.shared_pool();
        let request_id = call.request_id.to_owned();
        let runtime = tokio::runtime::Handle::current();
        let root = target.root.clone();
        let paths = arguments.selected_paths.clone();
        let effect = json!({
            "kind": "workspace_isolate",
            "sourceWorkspaceId": target.id,
            "workspaceId": workspace_id,
            "baseSnapshotId": snapshot_id,
        });
        let task_id = task.task_id.clone();
        let build_dir = dir.clone();
        let (plan, manifest, tree, cleanup) = tokio::task::spawn_blocking(move || {
            let open = root.open(&protected).map_err(fs_error)?;
            let Some(repo) = Repo::at(&root.path) else {
                return Err(unsupported(json!({
                    "reason": "no_repository",
                    "unsupported": [],
                })));
            };
            let selected = paths.map(|p| selections(&open, &p)).transpose()?;
            let plan = plan(&open, &repo, selected)?;
            runtime
                .block_on(tasks::record_effect(&pool, &task_id, &request_id, &effect))
                .map_err(|error| {
                    tracing::error!(%error, "isolation intent was not recorded");
                    CommandError::new(ErrorCode::ExecutionFailed, "the isolation was not recorded")
                })?;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&workspaces_dir)
                .map_err(io_error)?;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&build_dir)
                .map_err(io_error)?;
            let cleanup = Cleanup(Some(build_dir.clone()));
            let tree = build_dir.join("tree");
            let store = build_dir.join("base");
            for dir in [&tree, &store] {
                std::fs::DirBuilder::new()
                    .mode(0o755)
                    .create(dir)
                    .map_err(io_error)?;
            }
            let manifest = materialize(&open, &repo, &plan, &tree, &store)?;
            let tree = tree.canonicalize().map_err(io_error)?;
            Ok((plan, manifest, tree, cleanup))
        })
        .await
        .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the isolation stopped"))??;

        let bytes: u64 = manifest.iter().filter_map(|e| e["size"].as_u64()).sum();
        let document = json!({
            "snapshotId": snapshot_id,
            "sourceWorkspaceId": target.id,
            "headCommit": plan.head,
            "selected": plan.selected,
            "excluded": plan.excluded,
            "entries": manifest,
        });
        let text = document.to_string();
        let manifest_sha = digest(text.as_bytes());
        let stored = call
            .artifacts
            .put(NewArtifact {
                task: &task,
                invocation_id: invocation,
                producer: "workspace.isolate",
                bytes: text.clone().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some("workspace base manifest"),
            })
            .await?;
        let artifact_id = stored.row["artifactId"].as_str().unwrap_or_default();
        let created = now();
        let mut tx = call.tasks.pool().begin().await.map_err(lookup_failed)?;
        sqlx::query(
            "INSERT INTO command_workspace_snapshots (id, task_id, project_id, source_workspace_id, \
             head_commit, manifest, manifest_sha256, manifest_artifact_id, entries, size_bytes, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&snapshot_id)
        .bind(&task.task_id)
        .bind(&task.project_id)
        .bind(&target.id)
        .bind(&plan.head)
        .bind(&text)
        .bind(&manifest_sha)
        .bind(artifact_id)
        .bind(manifest.len() as i64)
        .bind(bytes as i64)
        .bind(&created)
        .execute(&mut *tx)
        .await
        .map_err(lookup_failed)?;
        sqlx::query(
            "INSERT INTO command_isolated_workspaces (id, task_id, project_id, source_workspace_id, \
             base_snapshot_id, root, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&workspace_id)
        .bind(&task.task_id)
        .bind(&task.project_id)
        .bind(&target.id)
        .bind(&snapshot_id)
        .bind(tree.display().to_string())
        .bind(&created)
        .execute(&mut *tx)
        .await
        .map_err(lookup_failed)?;
        tx.commit().await.map_err(lookup_failed)?;
        let mut cleanup = cleanup;
        cleanup.0 = None;
        let mut artifact = reference(&stored.row);
        artifact["redacted"] = stored.row["redacted"].clone();
        let left_total = plan.left_behind.len();
        Ok(json!({
            "workspaceId": workspace_id,
            "sourceWorkspaceId": target.id,
            "baseSnapshotId": snapshot_id,
            "headCommit": plan.head,
            "entries": manifest.len(),
            "bytes": bytes,
            "selected": plan.selected.iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "leftBehind": plan.left_behind.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "leftBehindTotal": left_total,
            "excluded": plan.excluded.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "manifestSha256": manifest_sha,
            "manifestArtifact": artifact,
        }))
    }
}
