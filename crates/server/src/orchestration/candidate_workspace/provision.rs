use super::{
    git::{Git, MAX_SMALL_OUTPUT},
    paths::{exclusion_reason, relative_slash, validate_link_target, validate_relative_path},
    validate_opaque_id, EntryKind, ExcludedPath, ExcludedWipReport, WorkspaceError,
    WorkspaceRecord,
};
use rushdino_common::PilotWorkspace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX_TREE_LIST_BYTES: usize = 128 * 1024 * 1024;
const MAX_SYMLINK_TARGET_BYTES: usize = 4096;
const WORKSPACE_ARCHIVE_VERSION: u32 = 1;
const MAX_WORKSPACE_ARCHIVE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct BaseEntry {
    pub oid: String,
    pub mode: u32,
    pub kind: EntryKind,
}

#[derive(Clone, Debug)]
struct SourceSnapshot {
    head: String,
    excluded_wip: ExcludedWipReport,
}

#[derive(Clone)]
struct IndexEntry {
    mode: u32,
    oid: String,
    stage: u8,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceArchive {
    schema_version: u32,
    record: WorkspaceRecord,
    digest: String,
}

pub(super) fn provision_blocking(
    root: &Path,
    id: &str,
    workspace: &PilotWorkspace,
    base_commit: &str,
) -> Result<WorkspaceRecord, WorkspaceError> {
    validate_opaque_id(id)?;
    validate_opaque_id(&workspace.id).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if !workspace.root.is_absolute() || workspace.editable_paths.is_empty() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let source_root = workspace
        .root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if !source_root.is_dir() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let source_git = Git::new(&source_root);
    let source_top = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
        "rev-parse",
    )?;
    let source_top = PathBuf::from(source_top)
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if source_top != source_root {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let candidate_root_preview = canonicalize_target(root)?;
    if candidate_root_preview.starts_with(&source_root)
        || source_root.starts_with(&candidate_root_preview)
    {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    super::git::set_private_dir(root)?;
    let candidate_root = root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if candidate_root != candidate_root_preview {
        return Err(WorkspaceError::InvalidWorkspace);
    }

    validate_workspace_policy(workspace)?;
    let common_dir_text = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--git-common-dir")],
        "rev-parse",
    )?;
    let common_dir = resolve_git_path(&source_root, &common_dir_text)?;
    let object_format = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--show-object-format")],
        "rev-parse",
    )?;
    let repo_identity = repository_identity(&source_root, &common_dir, &object_format);
    if let Some(record) = read_workspace_record(&candidate_root, id)? {
        if record.id != id
            || record.candidate_root != candidate_root
            || record.source_root != source_root
            || record.repo_identity != repo_identity
            || record.workspace != *workspace
            || record.base_commit != base_commit.to_ascii_lowercase()
        {
            return Err(WorkspaceError::WorktreeConflict);
        }
        verify_worktree_identity(&candidate_root, &record, true)?;
        super::capture::validate_blocking(&candidate_root, &record)?;
        return Ok(record);
    }
    let source_before = capture_source_snapshot(&source_git, &source_root)?;
    let base_commit = resolve_pinned_commit(&source_git, base_commit)?;
    let base_entries = load_base_tree(&source_git, &base_commit)?;

    let worktree_parent = candidate_root.join("worktrees");
    super::git::set_private_dir(&worktree_parent)?;
    let path = worktree_parent.join(id);
    if path.exists() || fs::symlink_metadata(&path).is_ok() {
        return Err(WorkspaceError::WorktreeConflict);
    }
    let path_text = path
        .to_str()
        .ok_or(WorkspaceError::UnsupportedFileType)?
        .to_owned();
    let add_args = [
        OsStr::new("worktree"),
        OsStr::new("add"),
        OsStr::new("--detach"),
        OsStr::new("--no-checkout"),
        OsStr::new("--"),
        OsStr::new(&path_text),
        OsStr::new(&base_commit),
    ];
    if let Err(error) = source_git.run(&add_args, "worktree add") {
        let _ = cleanup_worktree(&source_git, &path);
        return Err(error);
    }

    let result = (|| {
        let worktree_git = Git::new(&path);
        worktree_git.run(
            &[OsStr::new("read-tree"), OsStr::new(&base_commit)],
            "read-tree",
        )?;
        let excluded_base_paths = excluded_base_paths(&base_entries)?;
        set_skip_worktree(&worktree_git, &excluded_base_paths)?;
        materialize_base_tree(&source_git, &path, &base_entries)?;
        let git_admin_dir = worktree_admin_dir(&path)?;
        let source_after = capture_source_snapshot(&source_git, &source_root)?;
        if source_before.head != source_after.head
            || source_before.excluded_wip != source_after.excluded_wip
        {
            return Err(WorkspaceError::SourceChangedDuringProvision);
        }
        let record = WorkspaceRecord {
            id: id.to_owned(),
            candidate_root: candidate_root.clone(),
            path: path.clone(),
            source_root: source_root.clone(),
            git_admin_dir,
            repo_identity: repo_identity.clone(),
            source_head: source_before.head.clone(),
            base_commit: base_commit.clone(),
            excluded_wip: source_before.excluded_wip.clone(),
            excluded_base_paths,
            workspace: workspace.clone(),
        };
        super::capture::validate_blocking(&candidate_root, &record)?;
        publish_workspace_record(&record)?;
        Ok(record)
    })();
    if result.is_err() {
        cleanup_worktree(&source_git, &path)?;
    }
    result
}

pub(super) fn load_base_tree(
    git: &Git,
    base_commit: &str,
) -> Result<BTreeMap<String, BaseEntry>, WorkspaceError> {
    let bytes = git.capture(
        &[
            OsStr::new("ls-tree"),
            OsStr::new("-r"),
            OsStr::new("-z"),
            OsStr::new("--full-tree"),
            OsStr::new(base_commit),
        ],
        "ls-tree",
        MAX_TREE_LIST_BYTES,
    )?;
    let mut entries = BTreeMap::new();
    for record in bytes.split(|b| *b == 0).filter(|record| !record.is_empty()) {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or(WorkspaceError::UnsupportedFileType)?;
        let metadata =
            std::str::from_utf8(&record[..tab]).map_err(|_| WorkspaceError::UnsupportedFileType)?;
        let path = std::str::from_utf8(&record[tab + 1..])
            .map_err(|_| WorkspaceError::UnsupportedFileType)?;
        let mut fields = metadata.split_ascii_whitespace();
        let mode_text = fields.next().ok_or(WorkspaceError::UnsupportedFileType)?;
        let object_type = fields.next().ok_or(WorkspaceError::UnsupportedFileType)?;
        let oid = fields.next().ok_or(WorkspaceError::UnsupportedFileType)?;
        if fields.next().is_some() {
            return Err(WorkspaceError::UnsupportedFileType);
        }
        let relative = validate_relative_path(path)?;
        let mode =
            u32::from_str_radix(mode_text, 8).map_err(|_| WorkspaceError::UnsupportedFileType)?;
        if mode == 0o160000 || object_type == "commit" {
            return Err(WorkspaceError::SubmoduleUnsupported);
        }
        let kind = match mode {
            0o100644 | 0o100755 if object_type == "blob" => EntryKind::RegularFile,
            0o120000 if object_type == "blob" => EntryKind::Symlink,
            _ => return Err(WorkspaceError::UnsupportedFileType),
        };
        if entries
            .insert(
                relative_slash(&relative)?,
                BaseEntry {
                    oid: oid.to_owned(),
                    mode,
                    kind,
                },
            )
            .is_some()
        {
            return Err(WorkspaceError::UnsupportedFileType);
        }
    }
    Ok(entries)
}

pub(super) fn worktree_admin_dir(path: &Path) -> Result<PathBuf, WorkspaceError> {
    let dot_git = path.join(".git");
    let metadata = fs::symlink_metadata(&dot_git).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if !metadata.file_type().is_file() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let contents = fs::read_to_string(&dot_git).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    let target = contents
        .strip_prefix("gitdir: ")
        .and_then(|value| value.strip_suffix('\n'))
        .ok_or(WorkspaceError::InvalidWorkspace)?;
    let target = PathBuf::from(target);
    let target = if target.is_absolute() {
        target
    } else {
        path.join(target)
    };
    target
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)
}

pub(super) fn cleanup_worktree(git: &Git, path: &Path) -> Result<(), WorkspaceError> {
    let path = path.to_str().ok_or(WorkspaceError::UnsupportedFileType)?;
    git.run(
        &[
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--force"),
            OsStr::new("--"),
            OsStr::new(path),
        ],
        "worktree remove",
    )
    .map_err(|_| WorkspaceError::Io("worktree cleanup"))
}

fn read_workspace_record(root: &Path, id: &str) -> Result<Option<WorkspaceRecord>, WorkspaceError> {
    let path = root.join("workspaces").join(format!("{id}.json"));
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(WorkspaceError::Io("workspace record read")),
    };
    if !metadata.file_type().is_file() || metadata.len() as usize > MAX_WORKSPACE_ARCHIVE_BYTES {
        return Err(WorkspaceError::CandidateCorrupt);
    }
    let bytes = fs::read(path).map_err(|_| WorkspaceError::Io("workspace record read"))?;
    let archive: WorkspaceArchive =
        serde_json::from_slice(&bytes).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    if archive.schema_version != WORKSPACE_ARCHIVE_VERSION
        || archive.record.id != id
        || archive.digest != workspace_record_digest(&archive.record)?
    {
        return Err(WorkspaceError::CandidateCorrupt);
    }
    Ok(Some(archive.record))
}

fn publish_workspace_record(record: &WorkspaceRecord) -> Result<(), WorkspaceError> {
    let root = &record.candidate_root;
    let directory = root.join("workspaces");
    super::git::set_private_dir(&directory)?;
    let final_path = directory.join(format!("{}.json", record.id));
    let temporary = directory.join(format!(".pending-{}.tmp", uuid::Uuid::new_v4()));
    let mut archive = WorkspaceArchive {
        schema_version: WORKSPACE_ARCHIVE_VERSION,
        record: record.clone(),
        digest: String::new(),
    };
    archive.digest = workspace_record_digest(&archive.record)?;
    let bytes = serde_json::to_vec(&archive).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    if bytes.len() > MAX_WORKSPACE_ARCHIVE_BYTES {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    let mut file = super::git::create_private_file(&temporary)?;
    file.write_all(&bytes)
        .map_err(|_| WorkspaceError::Io("workspace record write"))?;
    file.sync_all()
        .map_err(|_| WorkspaceError::Io("workspace record sync"))?;
    drop(file);
    match fs::hard_link(&temporary, &final_path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&temporary);
            return Err(WorkspaceError::WorktreeConflict);
        }
        Err(_) => {
            let _ = fs::remove_file(&temporary);
            return Err(WorkspaceError::Io("workspace record publish"));
        }
    }
    fs::remove_file(&temporary).map_err(|_| WorkspaceError::Io("workspace record cleanup"))?;
    fs::File::open(directory)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| WorkspaceError::Io("workspace record sync"))?;
    Ok(())
}

fn workspace_record_digest(record: &WorkspaceRecord) -> Result<String, WorkspaceError> {
    let bytes = serde_json::to_vec(record).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn validate_workspace_policy(workspace: &PilotWorkspace) -> Result<(), WorkspaceError> {
    if workspace.allowed_base_refs.is_empty() || workspace.editable_paths.is_empty() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    for path in &workspace.editable_paths {
        let value = path.to_str().ok_or(WorkspaceError::InvalidWorkspace)?;
        validate_relative_path(value).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    }
    for input in &workspace.required_inputs {
        let value = input.to_str().ok_or(WorkspaceError::InvalidWorkspace)?;
        validate_relative_path(value).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    }
    Ok(())
}

pub(super) fn verify_worktree_identity(
    root: &Path,
    record: &WorkspaceRecord,
    require_initial_head: bool,
) -> Result<Git, WorkspaceError> {
    validate_opaque_id(&record.id)?;
    let candidate_root = root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    let source_root = record
        .source_root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if candidate_root != record.candidate_root
        || candidate_root.starts_with(&source_root)
        || source_root.starts_with(&candidate_root)
        || record.workspace.root.canonicalize().ok().as_ref() != Some(&source_root)
    {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let expected_path = candidate_root.join("worktrees").join(&record.id);
    if record.path != expected_path || !record.path.is_dir() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    if worktree_admin_dir(&record.path)? != record.git_admin_dir {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let source_git = Git::new(&source_root);
    let source_top = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
        "rev-parse",
    )?;
    if PathBuf::from(source_top).canonicalize().ok().as_ref() != Some(&source_root) {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let common_text = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--git-common-dir")],
        "rev-parse",
    )?;
    let common_dir = resolve_git_path(&source_root, &common_text)?;
    let object_format = capture_string(
        &source_git,
        &[OsStr::new("rev-parse"), OsStr::new("--show-object-format")],
        "rev-parse",
    )?;
    if repository_identity(&source_root, &common_dir, &object_format) != record.repo_identity
        || !record
            .git_admin_dir
            .starts_with(common_dir.join("worktrees"))
    {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let worktree_git = Git::new(&record.path);
    let top = capture_string(
        &worktree_git,
        &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
        "rev-parse",
    )?;
    if PathBuf::from(top).canonicalize().ok().as_ref() != Some(&record.path) {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let head = capture_string(
        &worktree_git,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("HEAD"),
        ],
        "rev-parse",
    )?;
    if require_initial_head && head != record.base_commit {
        return Err(WorkspaceError::InvalidBaseCommit);
    }
    if !require_initial_head && !worktree_git.is_ancestor(&record.base_commit, &head)? {
        return Err(WorkspaceError::InvalidBaseCommit);
    }
    Ok(worktree_git)
}

fn resolve_pinned_commit(git: &Git, value: &str) -> Result<String, WorkspaceError> {
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(WorkspaceError::InvalidBaseCommit);
    }
    let rev = format!("{value}^{{commit}}");
    let resolved = capture_string(
        git,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("--end-of-options"),
            OsStr::new(&rev),
        ],
        "rev-parse",
    )?;
    if resolved != value.to_ascii_lowercase() {
        return Err(WorkspaceError::InvalidBaseCommit);
    }
    Ok(resolved)
}

fn capture_source_snapshot(
    git: &Git,
    source_root: &Path,
) -> Result<SourceSnapshot, WorkspaceError> {
    let head = capture_string(
        git,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--verify"),
            OsStr::new("HEAD"),
        ],
        "rev-parse",
    )?;
    let index_listing = git.capture(
        &[
            OsStr::new("ls-files"),
            OsStr::new("--stage"),
            OsStr::new("-z"),
        ],
        "ls-files",
        MAX_SMALL_OUTPUT,
    )?;
    let committed = load_base_tree(git, &head)?;
    let mut indexed = BTreeMap::<Vec<u8>, Vec<IndexEntry>>::new();
    for record in index_listing
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
    {
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or(WorkspaceError::InvalidWorkspace)?;
        let header =
            std::str::from_utf8(&record[..tab]).map_err(|_| WorkspaceError::InvalidWorkspace)?;
        let mut fields = header.split_ascii_whitespace();
        let mode = u32::from_str_radix(fields.next().ok_or(WorkspaceError::InvalidWorkspace)?, 8)
            .map_err(|_| WorkspaceError::InvalidWorkspace)?;
        let oid = fields
            .next()
            .ok_or(WorkspaceError::InvalidWorkspace)?
            .to_owned();
        let stage = fields
            .next()
            .and_then(|value| value.parse::<u8>().ok())
            .ok_or(WorkspaceError::InvalidWorkspace)?;
        if fields.next().is_some() || stage > 3 {
            return Err(WorkspaceError::InvalidWorkspace);
        }
        indexed
            .entry(record[tab + 1..].to_vec())
            .or_default()
            .push(IndexEntry { mode, oid, stage });
    }
    let untracked = git.capture(
        &[
            OsStr::new("ls-files"),
            OsStr::new("--others"),
            OsStr::new("--exclude-standard"),
            OsStr::new("--directory"),
            OsStr::new("-z"),
        ],
        "ls-files",
        MAX_SMALL_OUTPUT,
    )?;
    let ignored = git.capture(
        &[
            OsStr::new("ls-files"),
            OsStr::new("--others"),
            OsStr::new("--ignored"),
            OsStr::new("--exclude-standard"),
            OsStr::new("--directory"),
            OsStr::new("-z"),
        ],
        "ls-files",
        MAX_SMALL_OUTPUT,
    )?;
    let index_path_text = capture_string(
        git,
        &[
            OsStr::new("rev-parse"),
            OsStr::new("--git-path"),
            OsStr::new("index"),
        ],
        "rev-parse",
    )?;
    let index_path = resolve_git_path(source_root, &index_path_text)?;
    let index_bytes = fs::read(index_path).map_err(|_| WorkspaceError::InvalidWorkspace)?;
    let mut digest = Sha256::new();
    digest.update(&index_bytes);
    digest.update(head.as_bytes());
    let mut staged_entries = 0_u64;
    let mut unstaged_entries = 0_u64;
    let mut conflicted_entries = 0_u64;
    let mut all_paths = indexed.keys().cloned().collect::<BTreeSet<_>>();
    for path in committed.keys() {
        all_paths.insert(path.as_bytes().to_vec());
    }
    for raw_path in all_paths {
        digest.update((raw_path.len() as u64).to_be_bytes());
        digest.update(&raw_path);
        let path = source_path_from_bytes(source_root, &raw_path)?;
        let index_entries = indexed
            .get(&raw_path)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let base_entry = std::str::from_utf8(&raw_path)
            .ok()
            .and_then(|path| committed.get(path));
        let stage_zero = index_entries.iter().find(|entry| entry.stage == 0);
        let staged_changed = match (base_entry, stage_zero) {
            (Some(base), Some(index)) => base.mode != index.mode || base.oid != index.oid,
            (Some(_), None) => true,
            (None, Some(_)) => true,
            (None, None) => false,
        };
        if staged_changed || index_entries.iter().any(|entry| entry.stage != 0) {
            staged_entries += 1;
        }
        if index_entries.iter().any(|entry| entry.stage != 0) {
            conflicted_entries += 1;
            digest.update(b"conflict");
            continue;
        }
        if let Some(index) = stage_zero {
            digest.update(index.mode.to_be_bytes());
            digest.update(index.oid.as_bytes());
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.file_type().is_file() => {
                    let mode = source_regular_mode(&metadata);
                    let oid = git.hash_file(&path, false)?;
                    digest.update(oid.as_bytes());
                    if mode != index.mode || oid != index.oid {
                        unstaged_entries += 1;
                    }
                }
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    let target =
                        fs::read_link(&path).map_err(|_| WorkspaceError::Io("source inspect"))?;
                    #[cfg(unix)]
                    use std::os::unix::ffi::OsStrExt;
                    let oid = git.hash_bytes(target.as_os_str().as_bytes(), false)?;
                    digest.update(oid.as_bytes());
                    if 0o120000 != index.mode || oid != index.oid {
                        unstaged_entries += 1;
                    }
                }
                Ok(_) => {
                    digest.update(b"unsupported");
                    unstaged_entries += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    digest.update(b"missing");
                    unstaged_entries += 1;
                }
                Err(_) => return Err(WorkspaceError::Io("source inspect")),
            }
        } else if !index_entries.is_empty() {
            digest.update(b"unmerged");
        }
    }
    digest.update(&untracked);
    digest.update(&ignored);
    let untracked_entries = untracked
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
        .count() as u64;
    let ignored_entries = ignored
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
        .count() as u64;
    Ok(SourceSnapshot {
        head,
        excluded_wip: ExcludedWipReport {
            status_digest: hex::encode(digest.finalize()),
            staged_entries,
            unstaged_entries,
            untracked_entries,
            ignored_entries,
            conflicted_entries,
        },
    })
}

pub(super) fn repository_identity(source: &Path, common: &Path, object_format: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(source.as_os_str().to_string_lossy().as_bytes());
    digest.update([0]);
    digest.update(common.as_os_str().to_string_lossy().as_bytes());
    digest.update([0]);
    digest.update(object_format.as_bytes());
    hex::encode(digest.finalize())
}

pub(super) fn resolve_git_path(root: &Path, value: &str) -> Result<PathBuf, WorkspaceError> {
    let path = PathBuf::from(value);
    let path = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    path.canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)
}

fn canonicalize_target(path: &Path) -> Result<PathBuf, WorkspaceError> {
    if !path.is_absolute() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    let mut ancestor = path;
    let mut suffix = Vec::new();
    while fs::symlink_metadata(ancestor).is_err() {
        suffix.push(
            ancestor
                .file_name()
                .ok_or(WorkspaceError::InvalidWorkspace)?
                .to_os_string(),
        );
        ancestor = ancestor.parent().ok_or(WorkspaceError::InvalidWorkspace)?;
    }
    let mut resolved = ancestor
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    for component in suffix.into_iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

fn source_path_from_bytes(root: &Path, bytes: &[u8]) -> Result<PathBuf, WorkspaceError> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let relative = PathBuf::from(OsString::from_vec(bytes.to_vec()));
        if relative.is_absolute()
            || relative
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err(WorkspaceError::InvalidWorkspace);
        }
        Ok(root.join(relative))
    }
    #[cfg(not(unix))]
    {
        let _ = (root, bytes);
        Err(WorkspaceError::UnsupportedFileType)
    }
}

fn source_regular_mode(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 != 0 {
            0o100755
        } else {
            0o100644
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0o100644
    }
}

fn excluded_base_paths(
    base: &BTreeMap<String, BaseEntry>,
) -> Result<Vec<ExcludedPath>, WorkspaceError> {
    let mut entries = BTreeSet::new();
    for path in base.keys() {
        if let Some(reason) = exclusion_reason(Path::new(path), false) {
            entries.insert((path.clone(), reason));
        }
    }
    Ok(entries
        .into_iter()
        .map(|(path, reason)| ExcludedPath { path, reason })
        .collect())
}

fn set_skip_worktree(git: &Git, excluded: &[ExcludedPath]) -> Result<(), WorkspaceError> {
    for batch in excluded.chunks(128) {
        let mut args = vec![
            OsString::from("update-index"),
            OsString::from("--skip-worktree"),
            OsString::from("--"),
        ];
        for item in batch {
            args.push(OsString::from(&item.path));
        }
        let args_ref = args.iter().map(OsString::as_os_str).collect::<Vec<_>>();
        git.run(&args_ref, "update-index")?;
    }
    Ok(())
}

fn materialize_base_tree(
    git: &Git,
    worktree: &Path,
    base: &BTreeMap<String, BaseEntry>,
) -> Result<(), WorkspaceError> {
    for (path, entry) in base {
        let relative = validate_relative_path(path)?;
        if exclusion_reason(&relative, false).is_some() {
            continue;
        }
        let destination = worktree.join(&relative);
        ensure_parent_directories(worktree, &relative)?;
        match entry.kind {
            EntryKind::RegularFile => {
                git.stream_object_to_file(&entry.oid, &destination, "cat-file")?;
                set_file_mode(&destination, entry.mode)?;
            }
            EntryKind::Symlink => {
                let bytes = git.capture(
                    &[
                        OsStr::new("cat-file"),
                        OsStr::new("blob"),
                        OsStr::new(&entry.oid),
                    ],
                    "cat-file",
                    MAX_SYMLINK_TARGET_BYTES,
                )?;
                if is_lfs_pointer(&bytes) {
                    return Err(WorkspaceError::LfsPointerUnresolved);
                }
                let target =
                    std::str::from_utf8(&bytes).map_err(|_| WorkspaceError::UnsupportedFileType)?;
                let target_path = Path::new(target);
                validate_link_target(&relative, target_path)?;
                create_symlink(target_path, &destination)?;
            }
        }
    }
    Ok(())
}

fn ensure_parent_directories(root: &Path, relative: &Path) -> Result<(), WorkspaceError> {
    let mut current = root.to_path_buf();
    let components = relative.components().collect::<Vec<_>>();
    for component in components.iter().take(components.len().saturating_sub(1)) {
        let std::path::Component::Normal(part) = component else {
            return Err(WorkspaceError::UnsupportedFileType);
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => return Err(WorkspaceError::UnsupportedFileType),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|_| WorkspaceError::Io("directory create"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&current, fs::Permissions::from_mode(0o700))
                        .map_err(|_| WorkspaceError::Io("directory permissions"))?;
                }
            }
            Err(_) => return Err(WorkspaceError::Io("directory inspect")),
        }
    }
    Ok(())
}

fn set_file_mode(path: &Path, mode: u32) -> Result<(), WorkspaceError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = match mode {
            0o100644 => 0o644,
            0o100755 => 0o755,
            _ => return Err(WorkspaceError::UnsupportedFileType),
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|_| WorkspaceError::Io("file permissions"))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Err(WorkspaceError::UnsupportedFileType)
    }
}

fn create_symlink(target: &Path, destination: &Path) -> Result<(), WorkspaceError> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, destination)
            .map_err(|_| WorkspaceError::Io("symlink create"))
    }
    #[cfg(not(unix))]
    {
        let _ = (target, destination);
        Err(WorkspaceError::UnsupportedFileType)
    }
}

pub(super) fn capture_string(
    git: &Git,
    args: &[&OsStr],
    operation: &'static str,
) -> Result<String, WorkspaceError> {
    let bytes = git.capture(args, operation, 4096)?;
    std::str::from_utf8(&bytes)
        .map(|value| value.trim().to_owned())
        .map_err(|_| WorkspaceError::GitFailed(operation))
}

fn is_lfs_pointer(bytes: &[u8]) -> bool {
    bytes.starts_with(b"version https://git-lfs.github.com/spec/v1\n")
        && bytes
            .windows(b"oid sha256:".len())
            .any(|w| w == b"oid sha256:")
        && bytes.windows(b"\nsize ".len()).any(|w| w == b"\nsize ")
}
