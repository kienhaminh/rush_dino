//! The immutable snapshot of a workspace a verification checks: scan, manifest and read-only copy.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, WorkspaceRoot};
use serde_json::{json, Value};

use super::{copies_root, store_error};
use crate::commands::{
    artifact_store::{Encoding, NewArtifact},
    files::fs_error,
    tasks::{now, TaskBinding},
    workspace_git::Repo,
    workspace_state::{scan_git, scan_tree, Now},
    CommandService,
};

pub(super) struct Snapshot {
    pub(super) workspace_id: String,
    pub(super) snapshot_id: String,
    pub(super) manifest_sha256: String,
    pub(super) artifact_id: String,
    pub(super) entries: Vec<Value>,
    pub(super) outputs: Vec<String>,
    pub(super) source: PathBuf,
    pub(super) copy: PathBuf,
}

impl Snapshot {
    pub(super) fn view(&self) -> Value {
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
pub(super) fn scan(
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

pub(super) fn manifest_sha(entries: &BTreeMap<String, Value>) -> String {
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
    /// Takes the immutable snapshot of one workspace and its read-only copy.
    pub(super) async fn capture(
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
            .ok_or_else(|| crate::commands::workspaces::not_found(workspace_id))?;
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
}
