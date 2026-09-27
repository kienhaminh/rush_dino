//! `workspace.status` and `workspace.diff`: bounded, read-only views of a
//! workspace against HEAD or an isolation snapshot.
use std::{collections::BTreeMap, path::PathBuf};

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, EntryKind, WorkspaceRoot, MAX_FILE_BYTES};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    artifact_store::{reference, Encoding, NewArtifact},
    files::fs_error,
    parse_arguments,
    tasks::now,
    workspace_git::Repo,
    workspace_state::{
        change_json, compare, fill_head_digests, git_mode, identity, is_binary, scan_git,
        scan_tree, Base, Change, Now, MAX_ENTRIES,
    },
    workspaces::{lookup_failed, resolve, Kind, Target},
    CommandHandler, Invocation,
};

const DEFAULT_LIMIT: usize = 200;
const MAX_LIMIT: usize = 500;
const MAX_TEXT_SIDE: u64 = 1024 * 1024;
const MAX_DIFF_TEXT: usize = 8 * 1024 * 1024;
const MAX_SELECTED: usize = 256;

pub(super) struct Status;
pub(super) struct Diff;

/// An isolation snapshot: its manifest and the store holding its bytes.
pub(super) struct Snapshot {
    pub id: String,
    pub source_workspace_id: String,
    pub head_commit: Option<String>,
    pub entries: BTreeMap<String, Base>,
    store: PathBuf,
}

impl Snapshot {
    /// Base bytes by digest, verified against it.
    fn bytes(&self, expected: &str) -> Result<Vec<u8>, CommandError> {
        let path = self.store.join(expected);
        let stored = std::fs::symlink_metadata(&path)
            .ok()
            .filter(|meta| meta.is_file())
            .and_then(|_| std::fs::read(&path).ok())
            .filter(|bytes| digest(bytes) == expected);
        stored.ok_or_else(|| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "the snapshot's stored base content is missing or altered",
            )
        })
    }
}

pub(super) async fn load_snapshot(
    call: &Invocation<'_>,
    task_id: &str,
    id: &str,
) -> Result<Snapshot, CommandError> {
    let row = sqlx::query(
        "SELECT s.manifest, s.source_workspace_id, s.head_commit, w.root \
         FROM command_workspace_snapshots s \
         JOIN command_isolated_workspaces w ON w.base_snapshot_id = s.id \
         WHERE s.id = ? AND s.task_id = ?",
    )
    .bind(id)
    .bind(task_id)
    .fetch_optional(call.tasks.pool())
    .await
    .map_err(lookup_failed)?
    .ok_or_else(|| {
        CommandError::new(
            ErrorCode::NotFound,
            "no snapshot with this id belongs to the task",
        )
        .with_details(json!({"baseSnapshotId": id}))
    })?;
    let manifest: Value = serde_json::from_str(&row.get::<String, _>("manifest"))
        .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "snapshot is unreadable"))?;
    let entries = manifest["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let mode = u32::from_str_radix(entry["mode"].as_str()?, 8).ok()? & 0o777;
            Some((
                entry["path"].as_str()?.to_owned(),
                Base {
                    mode,
                    digest: Some(entry["digest"].as_str()?.to_owned()),
                    oid: entry["oid"].as_str().map(str::to_owned),
                    size: entry["size"].as_u64()?,
                },
            ))
        })
        .collect();
    let root = PathBuf::from(row.get::<String, _>("root"));
    Ok(Snapshot {
        id: id.to_owned(),
        source_workspace_id: row.get("source_workspace_id"),
        head_commit: row.get("head_commit"),
        entries,
        store: root.parent().map(|p| p.join("base")).unwrap_or_default(),
    })
}

fn bounded_limit(limit: Option<i64>) -> Result<usize, CommandError> {
    match limit {
        None => Ok(DEFAULT_LIMIT),
        Some(n) if (1..=MAX_LIMIT as i64).contains(&n) => Ok(n as usize),
        Some(_) => Err(CommandError::invalid(format!(
            "limit must be 1-{MAX_LIMIT}"
        ))),
    }
}

/// Lexically checked, de-duplicated relative paths.
pub(super) fn selections(
    root: &WorkspaceRoot,
    paths: &[String],
) -> Result<Vec<String>, CommandError> {
    if paths.len() > MAX_SELECTED {
        return Err(CommandError::invalid(format!(
            "give at most {MAX_SELECTED} paths"
        )));
    }
    let mut out = Vec::new();
    for path in paths {
        let rel = root
            .relative(path.trim_end_matches('/'))
            .map_err(fs_error)?
            .display();
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    Ok(out)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CommandError> + Send + 'static,
) -> Result<T, CommandError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the workspace scan stopped"))?
}

fn repository(scan_head: &Option<String>, branch: &Option<String>) -> Value {
    json!({
        "kind": "git",
        "headCommit": scan_head,
        "branch": branch,
        "detached": scan_head.is_some() && branch.is_none(),
    })
}

fn excluded_json(excluded: &[(String, &'static str)], limit: usize) -> Value {
    Value::Array(
        excluded
            .iter()
            .take(limit)
            .map(|(path, reason)| json!({"path": path, "reason": reason}))
            .collect(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StatusArguments {
    workspace_id: String,
    limit: Option<i64>,
}

#[async_trait]
impl CommandHandler for Status {
    fn command_id(&self) -> &'static str {
        "workspace.status"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: StatusArguments = parse_arguments(arguments)?;
        let limit = bounded_limit(arguments.limit)?;
        let target = resolve(call, &arguments.workspace_id).await?;
        let protected = call.runtime.protected_dirs.clone();
        let mut data = match &target.kind {
            Kind::Folder => {
                let root = target.root.clone();
                blocking(move || {
                    let open = root.open(&protected).map_err(fs_error)?;
                    let Some(repo) = Repo::at(&root.path) else {
                        let (entries, truncated) = open.walk(MAX_ENTRIES).map_err(fs_error)?;
                        let listing: Vec<Value> = entries
                            .iter()
                            .map(|e| json!([e.path, e.kind.label(), e.size]))
                            .collect();
                        return Ok(json!({
                            "kind": "project_folder",
                            "repository": null,
                            "dirty": null,
                            "changes": [],
                            "totalChanges": 0,
                            "truncated": truncated,
                            "excluded": [],
                            "snapshot": {"digest": digest(json!(listing).to_string().as_bytes())},
                        }));
                    };
                    let scan = scan_git(&open, &repo)?;
                    let mut changes = compare(&scan);
                    let digest = identity(&json!({"head": scan.head}), &changes);
                    let total = changes.len();
                    changes.truncate(limit);
                    fill_head_digests(&repo, &mut changes)?;
                    Ok(json!({
                        "kind": "project_folder",
                        "repository": repository(&scan.head, &scan.branch),
                        "dirty": total > 0,
                        "changes": changes.iter().map(change_json).collect::<Vec<_>>(),
                        "totalChanges": total,
                        "truncated": total > limit,
                        "excluded": excluded_json(&scan.excluded, limit),
                        "snapshot": {"digest": digest},
                    }))
                })
                .await?
            }
            Kind::Isolated {
                base_snapshot_id,
                source_workspace_id,
            } => {
                let snapshot = load_snapshot(call, &target.task.task_id, base_snapshot_id).await?;
                let root = target.root.clone();
                let base_id = base_snapshot_id.clone();
                let mut data = blocking(move || {
                    let open = root.open(&protected).map_err(fs_error)?;
                    let scan = scan_tree(&open, snapshot.entries)?;
                    let changes = compare(&scan);
                    let anchor = json!({"snapshot": base_id});
                    Ok(json!({
                        "kind": "isolated",
                        "repository": null,
                        "dirty": !changes.is_empty(),
                        "changes": changes.iter().take(limit).map(change_json).collect::<Vec<_>>(),
                        "totalChanges": changes.len(),
                        "truncated": changes.len() > limit,
                        "excluded": [],
                        "snapshot": {"digest": identity(&anchor, &changes)},
                    }))
                })
                .await?;
                data["baseSnapshotId"] = json!(base_snapshot_id);
                data["sourceWorkspaceId"] = json!(source_workspace_id);
                data
            }
        };
        data["workspaceId"] = json!(target.id);
        Ok(data)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DiffArguments {
    workspace_id: String,
    base_snapshot_id: Option<String>,
    paths: Option<Vec<String>>,
}

enum DiffBase {
    Head,
    Snapshot(Snapshot),
}

/// Unified text for one change, or `None` when only metadata applies.
fn render(change: &Change, base: Option<&[u8]>, now: Option<&[u8]>) -> (String, bool) {
    let path = &change.path;
    let mut out = format!("diff a/{path} b/{path}\n");
    let base_digest = change.base.as_ref().and_then(|b| b.digest.clone());
    let now_digest = match &change.now {
        Some(Now::File(file)) => Some(file.digest.clone()),
        _ => None,
    };
    out.push_str(&format!(
        "{} {} -> {}\nindex {}..{}\n",
        change.kind,
        change.base.as_ref().map_or("-", |b| git_mode(b.mode)),
        match &change.now {
            Some(Now::File(file)) => git_mode(file.mode),
            _ => "-",
        },
        base_digest.as_deref().unwrap_or("0"),
        now_digest.as_deref().unwrap_or("0"),
    ));
    if let Some(reason) = change.reason.filter(|r| *r != "mode_change") {
        out.push_str(&format!("Not compared: {reason}\n"));
        return (out, false);
    }
    let textual = |side: Option<&[u8]>| {
        side.is_none_or(|bytes| bytes.len() as u64 <= MAX_TEXT_SIDE && !is_binary(bytes))
    };
    if !textual(base) || !textual(now) {
        out.push_str(&format!("Binary files a/{path} and b/{path} differ\n"));
        return (out, false);
    }
    let old = base.map(|b| String::from_utf8_lossy(b).into_owned());
    let new = now.map(|b| String::from_utf8_lossy(b).into_owned());
    if old == new {
        return (out, false);
    }
    let (from, to) = (
        if base.is_some() {
            format!("a/{path}")
        } else {
            "/dev/null".to_owned()
        },
        if now.is_some() {
            format!("b/{path}")
        } else {
            "/dev/null".to_owned()
        },
    );
    let old = old.unwrap_or_default();
    let new = new.unwrap_or_default();
    let diff = similar::TextDiff::from_lines(&old, &new);
    out.push_str(
        &diff
            .unified_diff()
            .context_radius(3)
            .header(&from, &to)
            .to_string(),
    );
    (out, true)
}

struct Rendered {
    files: Vec<Value>,
    total: usize,
    truncated: bool,
    text: String,
    /// What `workspace.integrate` may apply: every listed change.
    manifest: Value,
}

fn diff_blocking(
    root: WorkspaceRoot,
    repo: Option<Repo>,
    base: &DiffBase,
    target_kind_isolated: bool,
    selected: Option<Vec<String>>,
) -> Result<Rendered, CommandError> {
    let mut scan = match (&repo, target_kind_isolated) {
        (Some(repo), false) => scan_git(&root, repo)?,
        _ => scan_tree(&root, BTreeMap::new())?,
    };
    if let DiffBase::Snapshot(snapshot) = base {
        scan.base = snapshot.entries.clone();
    }
    let mut changes = compare(&scan);
    if let Some(selected) = &selected {
        changes.retain(|c| c.under(selected));
    }
    let total = changes.len();
    let truncated_list = total > MAX_LIMIT;
    changes.truncate(MAX_LIMIT);
    let head_bytes = match (base, &repo) {
        (DiffBase::Head, Some(repo)) => fill_head_digests(repo, &mut changes)?,
        _ => vec![None; changes.len()],
    };
    let mut text = String::new();
    let mut files = Vec::new();
    let mut entries = Vec::new();
    let mut truncated = truncated_list;
    for (change, head) in changes.iter().zip(head_bytes) {
        let base_bytes = match (base, &change.base) {
            (DiffBase::Snapshot(snapshot), Some(b)) => {
                Some(snapshot.bytes(b.digest.as_deref().unwrap_or_default())?)
            }
            _ => head,
        };
        let now_bytes = match &change.now {
            Some(Now::File(_)) => {
                let rel = root.relative(&change.path).map_err(fs_error)?;
                match root.inspect(&rel).map_err(fs_error)? {
                    Some(i) if i.kind == EntryKind::File && i.size <= MAX_FILE_BYTES => {
                        Some(root.read(&rel).map_err(fs_error)?.bytes)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        entries.push(json!({
            "path": change.path,
            "change": change.kind,
            "reason": change.reason,
            "baseDigest": change.base.as_ref().and_then(|b| b.digest.clone()),
            "baseMode": change.base.as_ref().map(|b| git_mode(b.mode)),
            "newDigest": now_bytes.as_deref().map(digest),
            "newMode": match &change.now {
                Some(Now::File(file)) => Some(git_mode(file.mode)),
                _ => None,
            },
        }));
        let mut entry = change_json(change);
        let binary = [&base_bytes, &now_bytes]
            .iter()
            .any(|side| side.as_deref().is_some_and(is_binary));
        let (chunk, hunks) = if text.len() < MAX_DIFF_TEXT {
            render(change, base_bytes.as_deref(), now_bytes.as_deref())
        } else {
            truncated = true;
            (String::new(), false)
        };
        text.push_str(&chunk);
        let object = entry.as_object_mut().expect("change object");
        object.insert(
            "currentDigest".into(),
            now_bytes.as_deref().map(digest).into(),
        );
        object.insert("currentSize".into(), object["size"].clone());
        object.insert("currentMode".into(), object["mode"].clone());
        for key in ["digest", "size", "mode", "supported"] {
            object.remove(key);
        }
        object.insert("binary".into(), json!(binary));
        object.insert("hunks".into(), json!(hunks));
        files.push(entry);
    }
    Ok(Rendered {
        files,
        total,
        truncated,
        text,
        manifest: json!({"complete": !truncated_list, "entries": entries}),
    })
}

#[async_trait]
impl CommandHandler for Diff {
    fn command_id(&self) -> &'static str {
        "workspace.diff"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        data["artifact"]
            .is_object()
            .then(|| data["artifact"].clone())
            .into_iter()
            .collect()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: DiffArguments = parse_arguments(arguments)?;
        let target: Target = resolve(call, &arguments.workspace_id).await?;
        let task = target.task.clone();
        let (base, isolated) = match (&target.kind, &arguments.base_snapshot_id) {
            (
                Kind::Isolated {
                    base_snapshot_id, ..
                },
                requested,
            ) => {
                if requested.as_ref().is_some_and(|r| r != base_snapshot_id) {
                    return Err(CommandError::invalid(
                        "an isolated workspace diffs against its own base snapshot",
                    ));
                }
                let snapshot = load_snapshot(call, &task.task_id, base_snapshot_id).await?;
                (DiffBase::Snapshot(snapshot), true)
            }
            (Kind::Folder, Some(requested)) => {
                let snapshot = load_snapshot(call, &task.task_id, requested).await?;
                if snapshot.source_workspace_id != target.id {
                    return Err(CommandError::invalid(
                        "the snapshot was taken from another workspace",
                    ));
                }
                (DiffBase::Snapshot(snapshot), false)
            }
            (Kind::Folder, None) => (DiffBase::Head, false),
        };
        let protected = call.runtime.protected_dirs.clone();
        let root = target.root.clone();
        let paths = arguments.paths.clone();
        let (mut rendered, base, head) = blocking(move || {
            let open = root.open(&protected).map_err(fs_error)?;
            let selected = paths.map(|p| selections(&open, &p)).transpose()?;
            let repo = if isolated { None } else { Repo::at(&root.path) };
            if matches!(base, DiffBase::Head) && repo.is_none() {
                return Err(CommandError::invalid(
                    "the folder is not a Git repository; give baseSnapshotId",
                ));
            }
            let head = match (&base, &repo) {
                (DiffBase::Head, Some(repo)) => repo.head()?,
                _ => None,
            };
            let rendered = diff_blocking(open, repo, &base, isolated, selected)?;
            Ok((rendered, base, head))
        })
        .await?;
        let (base_json, base_kind, base_snapshot, base_commit) = match &base {
            DiffBase::Head => (
                json!({"kind": "head", "commit": head, "snapshotId": null}),
                "head",
                None,
                head.clone(),
            ),
            DiffBase::Snapshot(snapshot) => (
                json!({"kind": "snapshot", "commit": snapshot.head_commit, "snapshotId": snapshot.id}),
                "snapshot",
                Some(snapshot.id.clone()),
                snapshot.head_commit.clone(),
            ),
        };
        let artifact = if rendered.files.is_empty() {
            Value::Null
        } else {
            let invocation = call.invocation_id.ok_or_else(|| {
                CommandError::new(ErrorCode::ExecutionFailed, "the diff was not recorded")
            })?;
            let stored = call
                .artifacts
                .put(NewArtifact {
                    task: &task,
                    invocation_id: invocation,
                    producer: "workspace.diff",
                    bytes: rendered.text.into_bytes(),
                    mime_type: "text/x-diff",
                    encoding: Encoding::Utf8,
                    display_name: Some(&format!("{} diff", target.id)),
                })
                .await?;
            let artifact_id = stored.row["artifactId"].as_str().unwrap_or_default();
            let files = isolated.then(|| rendered.manifest.take().to_string());
            sqlx::query(
                "INSERT INTO command_workspace_diffs (artifact_id, task_id, workspace_id, base_kind, \
                 base_snapshot_id, base_commit, files, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(artifact_id)
            .bind(&task.task_id)
            .bind(&target.id)
            .bind(base_kind)
            .bind(&base_snapshot)
            .bind(&base_commit)
            .bind(files)
            .bind(now())
            .execute(call.tasks.pool())
            .await
            .map_err(lookup_failed)?;
            let mut reference = reference(&stored.row);
            reference["redacted"] = stored.row["redacted"].clone();
            reference
        };
        Ok(json!({
            "workspaceId": target.id,
            "base": base_json,
            "files": rendered.files,
            "totalFiles": rendered.total,
            "truncated": rendered.truncated,
            "artifact": artifact,
        }))
    }
}
