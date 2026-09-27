//! `workspace.integrate`: applies a diff `workspace.diff` recorded for an
//! isolated workspace to the folder it was isolated from, one file at a
//! time. Paths the user changed since isolation are reported and left
//! alone; each write is journaled before it happens and never repeated.
use std::cell::Cell;

use async_trait::async_trait;
use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{digest, Condition, EntryKind, FsError, WorkspaceRoot};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{
    artifact_store::{reference, Encoding, NewArtifact},
    files::fs_error,
    parse_arguments,
    workspace_commands::{load_snapshot, Snapshot},
    workspace_journal::{Header, Journal, Step},
    workspace_state::{current, Budget, Now},
    workspaces::{lookup_failed, resolve, Kind, RootSpec},
    CommandHandler, Invocation,
};

const MAX_LISTED: usize = 200;

pub(super) struct Integrate;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntegrateArguments {
    workspace_id: String,
    target_workspace_id: String,
    base_snapshot_id: String,
    diff_artifact_id: String,
}

/// One change of the recorded diff.
struct Change {
    path: String,
    change: String,
    base_digest: Option<String>,
    base_mode: u32,
    new_digest: Option<String>,
}

fn rejected(reason: &str, message: &str) -> CommandError {
    CommandError::invalid(message.to_owned()).with_details(json!({"reason": reason}))
}

fn altered() -> CommandError {
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "the diff artifact's bytes no longer match their recorded digest",
    )
    .with_details(json!({"reason": "artifact_altered"}))
}

/// The diff's changes, only when it was recorded by `workspace.diff` for
/// this workspace and base, listed everything and is intact.
async fn recorded_diff(
    call: &Invocation<'_>,
    task_id: &str,
    artifact_id: &str,
    workspace_id: &str,
    snapshot: &Snapshot,
) -> Result<Vec<Change>, CommandError> {
    let stored = call.artifacts.owned(task_id, artifact_id).await?;
    let row = sqlx::query(
        "SELECT workspace_id, base_kind, base_snapshot_id, files FROM command_workspace_diffs \
         WHERE artifact_id = ? AND task_id = ?",
    )
    .bind(artifact_id)
    .bind(task_id)
    .fetch_optional(call.tasks.pool())
    .await
    .map_err(lookup_failed)?
    .ok_or_else(|| {
        rejected(
            "not_a_recorded_diff",
            "the artifact was not recorded by workspace.diff",
        )
    })?;
    let files: Option<Value> = row
        .get::<Option<String>, _>("files")
        .and_then(|files| serde_json::from_str(&files).ok());
    let matches = row.get::<String, _>("workspace_id") == workspace_id
        && row.get::<String, _>("base_kind") == "snapshot"
        && row.get::<Option<String>, _>("base_snapshot_id").as_deref() == Some(&snapshot.id);
    let Some(files) = files.filter(|_| matches) else {
        return Err(rejected(
            "diff_provenance",
            "the diff was recorded for another workspace or base",
        ));
    };
    if files["complete"] != Value::Bool(true) {
        return Err(rejected(
            "diff_truncated",
            "the diff did not list every change; record a diff of selected paths",
        ));
    }
    let bytes = call
        .artifacts
        .read_range(&stored, 0, stored.size as usize)
        .await
        .map_err(|_| altered())?;
    if digest(&bytes) != stored.sha256 {
        return Err(altered());
    }
    let mut changes = Vec::new();
    let mut unsupported = Vec::new();
    for entry in files["entries"].as_array().into_iter().flatten() {
        let text = |key: &str| entry[key].as_str().map(str::to_owned);
        let path = text("path").unwrap_or_default();
        let change = text("change").unwrap_or_default();
        let new_mode = text("newMode");
        let reason = match (entry["reason"].as_str(), change.as_str()) {
            (Some(reason), _) => Some(reason),
            (None, "added") if new_mode.as_deref() == Some("100755") => Some("executable"),
            (None, "added" | "modified") if text("newDigest").is_none() => Some("not_captured"),
            (None, "added" | "modified" | "deleted") => None,
            (None, _) => Some("unsupported_change"),
        };
        if let Some(reason) = reason {
            unsupported.push(json!({"path": path, "change": change, "reason": reason}));
            continue;
        }
        let base = snapshot.entries.get(&path);
        if base.and_then(|b| b.digest.clone()) != text("baseDigest") {
            return Err(rejected(
                "diff_provenance",
                "the diff does not match its base snapshot",
            ));
        }
        changes.push(Change {
            path,
            change,
            base_digest: text("baseDigest"),
            base_mode: base.map_or(0o644, |b| b.mode),
            new_digest: text("newDigest"),
        });
    }
    if !unsupported.is_empty() {
        let total = unsupported.len();
        unsupported.truncate(MAX_LISTED);
        return Err(CommandError::new(
            ErrorCode::UnsupportedSnapshot,
            "the diff has changes integration cannot apply; nothing was written",
        )
        .with_details(json!({
            "reason": "unsupported_changes",
            "unsupported": unsupported,
            "total": total,
            "truncated": total > MAX_LISTED,
        })));
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
}

/// The isolated file's bytes when they still match the recorded diff.
fn isolated_bytes(root: &WorkspaceRoot, change: &Change) -> Result<Option<Vec<u8>>, String> {
    let rel = root
        .relative(&change.path)
        .map_err(|_| change.path.clone())?;
    match &change.new_digest {
        None => match root.inspect(&rel) {
            Ok(None) => Ok(None),
            _ => Err(change.path.clone()),
        },
        Some(expected) => match root.read(&rel) {
            Ok(read) if read.digest == *expected => Ok(Some(read.bytes)),
            _ => Err(change.path.clone()),
        },
    }
}

fn isolated_changed(paths: Vec<String>) -> CommandError {
    let total = paths.len();
    CommandError::new(
        ErrorCode::ContentConflict,
        "the isolated workspace changed after the diff was recorded; record a new diff",
    )
    .with_details(json!({
        "reason": "isolated_changed",
        "paths": paths.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
        "total": total,
    }))
}

/// Whether an existing ancestor of `path` is not a directory.
fn parent_blocked(root: &WorkspaceRoot, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    for end in 1..parts.len() {
        let Ok(rel) = root.relative(&parts[..end].join("/")) else {
            return true;
        };
        match root.inspect(&rel) {
            Ok(None) => return false,
            Ok(Some(found)) if found.kind == EntryKind::Directory => {}
            _ => return true,
        }
    }
    false
}

/// The step for one change against the target as it is now.
fn preflight(
    root: &WorkspaceRoot,
    change: &Change,
    budget: &mut Budget,
) -> Result<Step, CommandError> {
    let mut step = Step::planned(
        change.path.clone(),
        change.change.clone(),
        change.base_digest.clone(),
        change.new_digest.clone(),
    );
    let expected_mode = if change.change == "added" {
        0o644
    } else {
        change.base_mode
    };
    match current(root, &change.path, 40, budget)? {
        Some(Now::Unsupported(_)) => step.conflict("preflight", "type_changed", None),
        Some(Now::File(file)) => {
            let now = Some(file.digest.clone());
            let (at_new, at_base) = (now == change.new_digest, now == change.base_digest);
            if (at_new || at_base) && file.mode != expected_mode {
                step.conflict("preflight", "mode_changed", now);
            } else if at_new {
                step.state = "already_applied";
                step.current_digest = now;
            } else if !at_base {
                step.conflict("preflight", "content_changed", now);
            }
        }
        None => match change.change.as_str() {
            "deleted" => step.state = "already_applied",
            "added" if parent_blocked(root, &change.path) => {
                step.conflict("preflight", "parent_blocked", None)
            }
            "added" => {}
            _ => step.conflict("preflight", "deleted", None),
        },
    }
    Ok(step)
}

enum Halt {
    /// A user edit landed while applying.
    Conflict,
    Failed(CommandError),
    /// The journal could not be written; nothing more is recorded.
    Journal,
}

/// Applies step `index`, journaling it as `applying` right before the
/// target changes and `applied` right after.
fn apply(
    target: &WorkspaceRoot,
    source: &WorkspaceRoot,
    journal: &mut Journal,
    index: usize,
    change: &Change,
    runtime: &tokio::runtime::Handle,
) -> Result<(), Halt> {
    let journal_down = Cell::new(false);
    let bytes = match isolated_bytes(source, change) {
        Ok(bytes) => bytes,
        Err(path) => {
            journal.steps[index].state = "not_applied";
            return Err(Halt::Failed(isolated_changed(vec![path])));
        }
    };
    let rel = target
        .relative(&change.path)
        .map_err(|e| Halt::Failed(fs_error(e)))?;
    let mark = |journal: &mut Journal| -> Result<(), FsError> {
        journal.steps[index].state = "applying";
        runtime.block_on(journal.save(index)).map_err(|error| {
            tracing::error!(%error, "integration journal write failed");
            journal_down.set(true);
            FsError::Io(std::io::Error::other("journal not written"))
        })
    };
    let result = match change.change.as_str() {
        "deleted" => target.remove(
            &rel,
            change.base_digest.as_deref().unwrap_or_default(),
            || mark(journal),
        ),
        "modified" => target
            .replace(
                &rel,
                Condition::Digest(change.base_digest.as_deref().unwrap_or_default()),
                bytes.as_deref().unwrap_or_default(),
                |_| mark(journal),
            )
            .map(|_| ()),
        _ => {
            let parent_missing = change.path.rsplit_once('/').is_some_and(|(parent, _)| {
                target
                    .relative(parent)
                    .and_then(|rel| target.inspect(&rel))
                    .is_ok_and(|found| found.is_none())
            });
            if parent_missing {
                mark(journal)
                    .and_then(|()| target.create_parents(&rel))
                    .and_then(|created| {
                        journal.steps[index].created_dirs = created;
                        target.replace(
                            &rel,
                            Condition::CreateOnly,
                            bytes.as_deref().unwrap_or_default(),
                            |_| Ok(()),
                        )
                    })
                    .map(|_| ())
            } else {
                target
                    .replace(
                        &rel,
                        Condition::CreateOnly,
                        bytes.as_deref().unwrap_or_default(),
                        |_| mark(journal),
                    )
                    .map(|_| ())
            }
        }
    };
    if journal_down.get() {
        return Err(Halt::Journal);
    }
    let step = &mut journal.steps[index];
    let halt = match result {
        Ok(()) => {
            step.state = "applied";
            step.current_digest = step.new_digest.clone();
            None
        }
        Err(FsError::NotFound(_)) if change.change == "deleted" => {
            step.state = "already_applied";
            None
        }
        Err(FsError::Conflict { current, .. }) => {
            let mut observed = step.clone();
            observed.observe(Some(target));
            let current = current.or(observed.current_digest);
            if current.is_some() && current == step.new_digest {
                step.state = "already_applied";
                step.current_digest = current;
                None
            } else {
                step.conflict("apply", "content_changed", current);
                Some(Halt::Conflict)
            }
        }
        Err(FsError::NotFound(_)) => {
            step.conflict("apply", "deleted", None);
            Some(Halt::Conflict)
        }
        Err(error) => {
            step.observe(Some(target));
            Some(Halt::Failed(fs_error(error)))
        }
    };
    runtime.block_on(journal.save(index)).map_err(|error| {
        tracing::error!(%error, "integration journal write failed");
        Halt::Journal
    })?;
    halt.map_or(Ok(()), Err)
}

#[async_trait]
impl CommandHandler for Integrate {
    fn command_id(&self) -> &'static str {
        "workspace.integrate"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    fn artifacts(&self, data: &Value) -> Vec<Value> {
        data["journalArtifact"]
            .is_object()
            .then(|| data["journalArtifact"].clone())
            .into_iter()
            .collect()
    }

    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError> {
        let arguments: IntegrateArguments = parse_arguments(arguments)?;
        let source = resolve(call, &arguments.workspace_id).await?;
        let Kind::Isolated {
            base_snapshot_id,
            source_workspace_id,
        } = source.kind.clone()
        else {
            return Err(rejected(
                "not_isolated",
                "workspaceId must name a workspace this task isolated",
            ));
        };
        if base_snapshot_id != arguments.base_snapshot_id {
            return Err(rejected(
                "wrong_snapshot",
                "baseSnapshotId is not the isolated workspace's base snapshot",
            ));
        }
        let target = resolve(call, &arguments.target_workspace_id).await?;
        if !matches!(target.kind, Kind::Folder) || target.id != source_workspace_id {
            return Err(rejected(
                "wrong_target",
                "targetWorkspaceId must be the folder the workspace was isolated from",
            )
            .with_details(
                json!({"reason": "wrong_target", "sourceWorkspaceId": source_workspace_id}),
            ));
        }
        let task = source.task.clone();
        let snapshot = load_snapshot(call, &task.task_id, &base_snapshot_id).await?;
        let changes = recorded_diff(
            call,
            &task.task_id,
            &arguments.diff_artifact_id,
            &source.id,
            &snapshot,
        )
        .await?;
        let invocation = call.invocation_id.ok_or_else(|| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "the integration was not recorded",
            )
        })?;
        let protected = call.runtime.protected_dirs.clone();
        let (source_root, target_root) = (source.root.clone(), target.root.clone());
        let (changes, steps) = tokio::task::spawn_blocking(move || {
            let isolated = source_root.open(&protected).map_err(fs_error)?;
            let changed: Vec<String> = changes
                .iter()
                .filter_map(|change| isolated_bytes(&isolated, change).err())
                .collect();
            if !changed.is_empty() {
                return Err(isolated_changed(changed));
            }
            let root = target_root.open(&protected).map_err(fs_error)?;
            let mut budget = Budget::default();
            let steps = changes
                .iter()
                .map(|change| preflight(&root, change, &mut budget))
                .collect::<Result<Vec<_>, _>>()?;
            Ok((changes, steps))
        })
        .await
        .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the integration stopped"))??;

        let journal = Journal::create(
            call.tasks.shared_pool(),
            Header {
                task_id: task.task_id.clone(),
                request_id: call.request_id.to_owned(),
                invocation_id: invocation.to_owned(),
                workspace_id: source.id.clone(),
                target_workspace_id: target.id.clone(),
                base_snapshot_id: base_snapshot_id.clone(),
                diff_artifact_id: arguments.diff_artifact_id.clone(),
            },
            steps,
        )
        .await
        .map_err(|error| {
            tracing::error!(%error, "integration journal was not recorded");
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "the integration was not recorded",
            )
        })?;
        let protected = call.runtime.protected_dirs.clone();
        let runtime = tokio::runtime::Handle::current();
        let (source_root, target_root): (RootSpec, RootSpec) = (source.root, target.root);
        let (journal, halt) = tokio::task::spawn_blocking(move || {
            let mut journal = journal;
            let opened = source_root
                .open(&protected)
                .and_then(|source| Ok((source, target_root.open(&protected)?)));
            let (source, target) = match opened {
                Ok(roots) => roots,
                Err(error) => return (journal, Some(Halt::Failed(fs_error(error)))),
            };
            let mut halt = None;
            for (index, change) in changes.iter().enumerate() {
                if journal.steps[index].state != "pending" {
                    continue;
                }
                if halt.is_some() {
                    journal.steps[index].state = "not_applied";
                    continue;
                }
                if let Err(stop) = apply(&target, &source, &mut journal, index, change, &runtime) {
                    if matches!(stop, Halt::Journal) {
                        return (journal, Some(stop));
                    }
                    halt = Some(stop);
                }
            }
            (journal, halt)
        })
        .await
        .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "the integration stopped"))?;

        let journal_error = |journal: &Journal| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "the integration journal could not be written; the receipt reports what was applied",
            )
            .with_details(json!({"reason": "journal_unavailable", "effect": journal.effect()}))
        };
        if matches!(halt, Some(Halt::Journal)) {
            return Err(journal_error(&journal));
        }
        let state = match &halt {
            Some(_) => "stopped",
            None if journal.steps.iter().any(|s| s.state == "conflict") => "conflicts",
            None => "integrated",
        };
        journal.finish(state).await.map_err(|error| {
            tracing::error!(%error, "integration journal write failed");
            journal_error(&journal)
        })?;
        let artifact = match call
            .artifacts
            .put(NewArtifact {
                task: &task,
                invocation_id: invocation,
                producer: "workspace.integrate",
                bytes: journal.document(state).to_string().into_bytes(),
                mime_type: "application/json",
                encoding: Encoding::Utf8,
                display_name: Some("workspace integration journal"),
            })
            .await
        {
            Ok(stored) => reference(&stored.row),
            Err(error) => {
                tracing::warn!(code = ?error.code, "integration journal artifact was not stored");
                Value::Null
            }
        };
        let summary = journal.summary(state, artifact);
        match halt {
            None if state == "integrated" => Ok(summary),
            None => Err(CommandError::new(
                ErrorCode::ContentConflict,
                "paths the user changed since isolation were left unchanged; the other changes were applied",
            )
            .with_details(summary)),
            Some(Halt::Conflict) => Err(CommandError::new(
                ErrorCode::ContentConflict,
                "a target file changed while integrating; the integration stopped after the applied files",
            )
            .with_details(summary)),
            Some(Halt::Failed(error)) => {
                let mut details = summary;
                details["cause"] = json!({"code": error.code, "message": error.message, "details": error.details});
                Err(CommandError::new(
                    error.code,
                    "the integration stopped after the applied files; nothing was rolled back",
                )
                .with_details(details))
            }
            Some(Halt::Journal) => Err(journal_error(&journal)),
        }
    }
}
