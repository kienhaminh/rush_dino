//! Safe Git worktree provisioning and immutable candidate capture for pilot Work.
//!
//! This module never checks out into or stages the registered source checkout. It
//! creates a linked worktree without invoking checkout filters, materializes the
//! pinned tree from Git objects, and builds candidate diffs through a private index.

mod capture;
mod git;
mod paths;
mod provision;
mod storage;

use rushdino_common::PilotWorkspace;
use serde::{Deserialize, Serialize};
use std::{fmt, path::PathBuf};

const WORKSPACE_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct WorkspaceRecord {
    pub id: String,
    pub candidate_root: PathBuf,
    pub path: PathBuf,
    pub source_root: PathBuf,
    pub git_admin_dir: PathBuf,
    pub repo_identity: String,
    pub source_head: String,
    pub base_commit: String,
    pub excluded_wip: ExcludedWipReport,
    pub excluded_base_paths: Vec<ExcludedPath>,
    pub workspace: PilotWorkspace,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ExcludedWipReport {
    pub status_digest: String,
    pub staged_entries: u64,
    pub unstaged_entries: u64,
    pub untracked_entries: u64,
    pub ignored_entries: u64,
    pub conflicted_entries: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CandidateContext {
    pub owner_id: String,
    pub work_id: String,
    pub revision_id: String,
    pub run_id: String,
    pub attempt_id: String,
    pub node_id: String,
    #[serde(default)]
    pub declared_inputs: Vec<String>,
    pub declared_outputs: Vec<String>,
    pub max_bytes: u64,
    pub processes_stopped: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CandidateManifest {
    pub schema_version: u32,
    pub candidate_id: String,
    pub digest: String,
    pub workspace_id: String,
    pub base_commit: String,
    pub context: CandidateContext,
    pub files: Vec<CandidateFile>,
    pub declared_inputs: Vec<String>,
    pub declared_input_fingerprints: Vec<InputFingerprint>,
    pub excluded_paths: Vec<ExcludedPath>,
    pub inclusion_policy: String,
    pub exclusion_policy: String,
    /// Raw `git diff --binary` bytes encoded as lowercase hex.
    pub diff_hex: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct InputFingerprint {
    pub path: String,
    pub kind: InputKind,
    pub mode: Option<u32>,
    pub size_bytes: u64,
    pub entry_count: u64,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum InputKind {
    RegularFile,
    Symlink,
    Directory,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CandidateFile {
    pub path: String,
    pub change: FileChange,
    pub kind: EntryKind,
    pub base_mode: Option<u32>,
    pub mode: Option<u32>,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    /// Present for regular files. This is raw file data, including binary files.
    pub content_hex: Option<String>,
    /// Present for symlinks; the target is relative and contained by the worktree.
    pub symlink_target: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileChange {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum EntryKind {
    RegularFile,
    Symlink,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ExcludedPath {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WorkspaceError {
    InvalidId,
    InvalidWorkspace,
    InvalidBaseCommit,
    GitUnavailable,
    GitTimedOut,
    GitFailed(&'static str),
    Io(&'static str),
    WorktreeConflict,
    SourceChangedDuringProvision,
    ChildrenStillRunning,
    InputMissing,
    InputOutsideWorkspace,
    EditablePathViolation,
    UndeclaredOutput,
    UnsupportedFileType,
    SubmoduleUnsupported,
    LfsPointerUnresolved,
    SymlinkEscapesWorkspace,
    CandidateTooLarge,
    InvalidCandidate,
    CandidateMissing,
    CandidateConflict,
    CandidateCorrupt,
    CandidateDigestMismatch,
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("invalid opaque workspace or candidate id"),
            Self::InvalidWorkspace => f.write_str("registered workspace is invalid"),
            Self::InvalidBaseCommit => {
                f.write_str("base revision is not a pinned commit in this repository")
            }
            Self::GitUnavailable => f.write_str("Git is unavailable"),
            Self::GitTimedOut => f.write_str("Git exceeded the workspace operation timeout"),
            Self::GitFailed(operation) => write!(f, "Git {operation} failed"),
            Self::Io(operation) => write!(f, "workspace {operation} failed"),
            Self::WorktreeConflict => {
                f.write_str("managed worktree already exists or is registered elsewhere")
            }
            Self::SourceChangedDuringProvision => {
                f.write_str("source checkout changed while the isolated worktree was provisioned")
            }
            Self::ChildrenStillRunning => {
                f.write_str("candidate cannot be frozen before all owned coding processes stop")
            }
            Self::InputMissing => f.write_str("a declared workspace input is missing"),
            Self::InputOutsideWorkspace => {
                f.write_str("a declared input is outside the registered workspace")
            }
            Self::EditablePathViolation => {
                f.write_str("candidate changes a path outside the editable scope")
            }
            Self::UndeclaredOutput => {
                f.write_str("candidate changes a path outside the Code node outputs")
            }
            Self::UnsupportedFileType => {
                f.write_str("workspace contains an unsupported file type or path")
            }
            Self::SubmoduleUnsupported => {
                f.write_str("Git submodules are unsupported in candidate workspaces")
            }
            Self::LfsPointerUnresolved => {
                f.write_str("workspace contains an unresolved Git LFS pointer")
            }
            Self::SymlinkEscapesWorkspace => {
                f.write_str("workspace symlink target escapes the registered worktree")
            }
            Self::CandidateTooLarge => {
                f.write_str("candidate exceeds its configured artifact size limit")
            }
            Self::InvalidCandidate => f.write_str("candidate context or manifest is invalid"),
            Self::CandidateMissing => f.write_str("candidate manifest is missing"),
            Self::CandidateConflict => {
                f.write_str("candidate artifact already exists with different content")
            }
            Self::CandidateCorrupt => f.write_str("candidate manifest is corrupt"),
            Self::CandidateDigestMismatch => {
                f.write_str("candidate manifest digest does not match the expected digest")
            }
        }
    }
}

impl std::error::Error for WorkspaceError {}

impl WorkspaceError {
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::InvalidId => "candidate_id_invalid",
            Self::InvalidWorkspace => "workspace_invalid",
            Self::InvalidBaseCommit => "base_commit_invalid",
            Self::GitUnavailable => "git_unavailable",
            Self::GitTimedOut => "workspace_git_timeout",
            Self::GitFailed("rev-parse") => "workspace_repository_invalid",
            Self::GitFailed("worktree add") => "worktree_provision_failed",
            Self::GitFailed("ls-tree") => "workspace_tree_invalid",
            Self::GitFailed("diff") => "candidate_diff_failed",
            Self::GitFailed("hash-object") => "candidate_hash_failed",
            Self::GitFailed(_) => "workspace_git_failed",
            Self::Io("worker") => "workspace_worker_failed",
            Self::Io("file read") => "workspace_file_read_failed",
            Self::Io("file write") => "workspace_file_write_failed",
            Self::Io(_) => "workspace_io_failed",
            Self::WorktreeConflict => "worktree_conflict",
            Self::SourceChangedDuringProvision => "source_changed_during_provision",
            Self::ChildrenStillRunning => "candidate_processes_running",
            Self::InputMissing => "workspace_input_missing",
            Self::InputOutsideWorkspace => "workspace_input_outside_root",
            Self::EditablePathViolation => "editable_path_violation",
            Self::UndeclaredOutput => "undeclared_output_violation",
            Self::UnsupportedFileType => "workspace_file_type_unsupported",
            Self::SubmoduleUnsupported => "submodule_unsupported",
            Self::LfsPointerUnresolved => "lfs_pointer_unresolved",
            Self::SymlinkEscapesWorkspace => "symlink_escape",
            Self::CandidateTooLarge => "candidate_too_large",
            Self::InvalidCandidate => "candidate_invalid",
            Self::CandidateMissing => "candidate_missing",
            Self::CandidateConflict => "candidate_conflict",
            Self::CandidateCorrupt => "candidate_corrupt",
            Self::CandidateDigestMismatch => "candidate_digest_mismatch",
        }
    }
}

pub(super) async fn provision(
    root: &std::path::Path,
    id: &str,
    workspace: &PilotWorkspace,
    base_commit: &str,
) -> Result<WorkspaceRecord, WorkspaceError> {
    let root = root.to_path_buf();
    let id = id.to_owned();
    let workspace = workspace.clone();
    let base_commit = base_commit.to_owned();
    tokio::task::spawn_blocking(move || {
        provision::provision_blocking(&root, &id, &workspace, &base_commit)
    })
    .await
    .map_err(|_| WorkspaceError::Io("worker"))?
}

pub(super) async fn freeze(
    root: &std::path::Path,
    workspace: &WorkspaceRecord,
    context: &CandidateContext,
) -> Result<CandidateManifest, WorkspaceError> {
    let root = root.to_path_buf();
    let workspace = workspace.clone();
    let context = context.clone();
    tokio::task::spawn_blocking(move || capture::freeze_blocking(&root, &workspace, &context))
        .await
        .map_err(|_| WorkspaceError::Io("worker"))?
}

pub(super) async fn validate(
    root: &std::path::Path,
    workspace: &WorkspaceRecord,
    declared_inputs: &[String],
) -> Result<(), WorkspaceError> {
    let root = root.to_path_buf();
    let workspace = workspace.clone();
    let declared_inputs = declared_inputs.to_vec();
    tokio::task::spawn_blocking(move || {
        capture::validate_blocking(&root, &workspace)?;
        paths::validate_required_inputs(
            &workspace.path,
            &workspace.workspace.required_inputs,
            &declared_inputs,
        )?;
        Ok(())
    })
    .await
    .map_err(|_| WorkspaceError::Io("worker"))?
}

pub(super) async fn read(
    root: &std::path::Path,
    candidate_id: &str,
    expected_digest: &str,
) -> Result<CandidateManifest, WorkspaceError> {
    let root = root.to_path_buf();
    let candidate_id = candidate_id.to_owned();
    let expected_digest = expected_digest.to_owned();
    tokio::task::spawn_blocking(move || {
        storage::read_blocking(&root, &candidate_id, &expected_digest)
    })
    .await
    .map_err(|_| WorkspaceError::Io("worker"))?
}

fn validate_opaque_id(value: &str) -> Result<(), WorkspaceError> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(WorkspaceError::InvalidId);
    }
    Ok(())
}

fn validate_context(context: &CandidateContext) -> Result<(), WorkspaceError> {
    for id in [
        &context.owner_id,
        &context.work_id,
        &context.revision_id,
        &context.run_id,
        &context.attempt_id,
        &context.node_id,
    ] {
        validate_opaque_id(id)?;
    }
    if context.max_bytes == 0 {
        return Err(WorkspaceError::InvalidCandidate);
    }
    Ok(())
}
