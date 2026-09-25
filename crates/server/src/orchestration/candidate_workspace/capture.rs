use super::{
    git::Git,
    paths::{
        exclusion_policy, exclusion_reason, inclusion_policy, relative_slash, validate_link_target,
        validate_relative_path, validate_required_inputs, within_editable_scope,
    },
    provision::{load_base_tree, verify_worktree_identity, BaseEntry},
    validate_context, CandidateContext, CandidateFile, CandidateManifest, EntryKind, ExcludedPath,
    FileChange, InputFingerprint, InputKind, WorkspaceError, WorkspaceRecord,
    WORKSPACE_SCHEMA_VERSION,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_DIFF_CAPTURE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
struct ActualEntry {
    mode: u32,
    kind: EntryKind,
    size_bytes: u64,
    sha256: String,
    git_oid: String,
    file_path: Option<PathBuf>,
    symlink_target: Option<String>,
}

pub(super) fn validate_blocking(
    root: &Path,
    workspace: &WorkspaceRecord,
) -> Result<(), WorkspaceError> {
    let git = verify_worktree_identity(root, workspace, true)?;
    validate_scope_roots(workspace)?;
    let base = load_base_tree(&Git::new(&workspace.source_root), &workspace.base_commit)?;
    let (actual, _) = collect_tree(&git, &workspace.path, &base, u64::MAX)?;
    let included_base = base
        .iter()
        .filter(|(path, _)| exclusion_reason(Path::new(path), false).is_none())
        .collect::<BTreeMap<_, _>>();
    if actual.len() != included_base.len() {
        return Err(WorkspaceError::InvalidWorkspace);
    }
    for (path, expected) in included_base {
        let Some(found) = actual.get(path) else {
            return Err(WorkspaceError::InvalidWorkspace);
        };
        if found.mode != expected.mode
            || found.kind != expected.kind
            || found.git_oid != expected.oid
        {
            return Err(WorkspaceError::InvalidWorkspace);
        }
    }
    validate_required_inputs(&workspace.path, &workspace.workspace.required_inputs, &[])?;
    Ok(())
}

pub(super) fn freeze_blocking(
    root: &Path,
    workspace: &WorkspaceRecord,
    context: &CandidateContext,
) -> Result<CandidateManifest, WorkspaceError> {
    if !context.processes_stopped {
        return Err(WorkspaceError::ChildrenStillRunning);
    }
    validate_context(context)?;
    let output_roots = context
        .declared_outputs
        .iter()
        .filter(|output| !output.starts_with("artifact:"))
        .map(|output| {
            output
                .strip_prefix("workspace:")
                .ok_or(WorkspaceError::UndeclaredOutput)
                .and_then(validate_relative_path)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let git = verify_worktree_identity(root, workspace, false)?;
    validate_scope_roots(workspace)?;
    let source_git = Git::new(&workspace.source_root);
    let base = load_base_tree(&source_git, &workspace.base_commit)?;
    let (actual, actual_excluded) = collect_tree(&git, &workspace.path, &base, context.max_bytes)?;
    let declared_inputs = validate_required_inputs(
        &workspace.path,
        &workspace.workspace.required_inputs,
        &context.declared_inputs,
    )?;
    let declared_input_fingerprints =
        fingerprint_inputs(&workspace.path, &actual, &declared_inputs)?;

    let mut changed_files = Vec::new();
    let mut index_changes = BTreeMap::<String, Option<(u32, String)>>::new();
    let all_paths = base
        .keys()
        .chain(actual.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut changed_bytes = 0_u64;
    for path in all_paths {
        let base_entry = base.get(&path);
        let actual_entry = actual.get(&path);
        if exclusion_reason(Path::new(&path), false).is_some() {
            continue;
        }
        let unchanged = match (base_entry, actual_entry) {
            (Some(base), Some(actual)) => {
                base.mode == actual.mode && base.kind == actual.kind && base.oid == actual.git_oid
            }
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            continue;
        }
        if !within_editable_scope(Path::new(&path), &workspace.workspace.editable_paths) {
            return Err(WorkspaceError::EditablePathViolation);
        }
        if !within_editable_scope(Path::new(&path), &output_roots) {
            return Err(WorkspaceError::UndeclaredOutput);
        }
        let change = match (base_entry, actual_entry) {
            (None, Some(_)) => FileChange::Added,
            (Some(_), None) => FileChange::Deleted,
            (Some(_), Some(_)) => FileChange::Modified,
            (None, None) => continue,
        };
        let kind = actual_entry
            .map(|entry| entry.kind)
            .or_else(|| base_entry.map(|entry| entry.kind))
            .ok_or(WorkspaceError::InvalidCandidate)?;
        let mut content_hex = None;
        let mut symlink_target = None;
        let mut sha256 = None;
        let mut size_bytes = 0;
        let mut current_mode = None;
        if let Some(actual) = actual_entry {
            size_bytes = actual.size_bytes;
            current_mode = Some(actual.mode);
            changed_bytes = changed_bytes
                .checked_add(actual.size_bytes)
                .ok_or(WorkspaceError::CandidateTooLarge)?;
            if changed_bytes > context.max_bytes {
                return Err(WorkspaceError::CandidateTooLarge);
            }
            sha256 = Some(actual.sha256.clone());
            match actual.kind {
                EntryKind::RegularFile => {
                    let bytes = read_file_limited(
                        actual
                            .file_path
                            .as_deref()
                            .ok_or(WorkspaceError::InvalidCandidate)?,
                        context.max_bytes,
                    )?;
                    if hex::encode(Sha256::digest(&bytes)) != actual.sha256
                        || Git::new(&workspace.path).hash_bytes(&bytes, true)? != actual.git_oid
                    {
                        return Err(WorkspaceError::InvalidCandidate);
                    }
                    content_hex = Some(hex::encode(&bytes));
                    index_changes.insert(path.clone(), Some((actual.mode, actual.git_oid.clone())));
                }
                EntryKind::Symlink => {
                    let target = actual
                        .symlink_target
                        .as_ref()
                        .ok_or(WorkspaceError::InvalidCandidate)?;
                    let oid = Git::new(&workspace.path).hash_bytes(target.as_bytes(), true)?;
                    if oid != actual.git_oid {
                        return Err(WorkspaceError::InvalidCandidate);
                    }
                    symlink_target = Some(target.clone());
                    index_changes.insert(path.clone(), Some((actual.mode, oid)));
                }
            }
        } else {
            index_changes.insert(path.clone(), None);
        }
        changed_files.push(CandidateFile {
            path,
            change,
            kind,
            base_mode: base_entry.map(|entry| entry.mode),
            mode: current_mode,
            size_bytes,
            sha256,
            content_hex,
            symlink_target,
        });
    }
    changed_files.sort_by(|left, right| left.path.cmp(&right.path));

    let mut excluded = workspace.excluded_base_paths.clone();
    excluded.extend(actual_excluded);
    excluded.sort_by(|left, right| (&left.path, &left.reason).cmp(&(&right.path, &right.reason)));
    excluded.dedup_by(|left, right| left.path == right.path && left.reason == right.reason);

    let diff = create_binary_diff(root, workspace, &index_changes, context.max_bytes)?;
    let candidate_id = uuid::Uuid::new_v4().to_string();
    let mut manifest = CandidateManifest {
        schema_version: WORKSPACE_SCHEMA_VERSION,
        candidate_id,
        digest: String::new(),
        workspace_id: workspace.workspace.id.clone(),
        base_commit: workspace.base_commit.clone(),
        context: context.clone(),
        files: changed_files,
        declared_inputs,
        declared_input_fingerprints,
        excluded_paths: excluded,
        inclusion_policy: inclusion_policy().to_owned(),
        exclusion_policy: exclusion_policy().to_owned(),
        diff_hex: hex::encode(diff),
    };
    manifest.digest = super::storage::digest(&manifest)?;
    super::storage::publish(root, &manifest)?;
    Ok(manifest)
}

fn collect_tree(
    git: &Git,
    root: &Path,
    base: &BTreeMap<String, BaseEntry>,
    max_bytes: u64,
) -> Result<(BTreeMap<String, ActualEntry>, Vec<ExcludedPath>), WorkspaceError> {
    let mut actual = BTreeMap::new();
    let mut excluded = BTreeMap::<String, String>::new();
    collect_directory(git, root, root, base, max_bytes, &mut actual, &mut excluded)?;
    Ok((
        actual,
        excluded
            .into_iter()
            .map(|(path, reason)| ExcludedPath { path, reason })
            .collect(),
    ))
}

fn collect_directory(
    git: &Git,
    root: &Path,
    directory: &Path,
    base: &BTreeMap<String, BaseEntry>,
    max_bytes: u64,
    actual: &mut BTreeMap<String, ActualEntry>,
    excluded: &mut BTreeMap<String, String>,
) -> Result<(), WorkspaceError> {
    let mut children = fs::read_dir(directory)
        .map_err(|_| WorkspaceError::Io("directory read"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| WorkspaceError::Io("directory read"))?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let path = child.path();
        let relative = path
            .strip_prefix(root)
            .map_err(|_| WorkspaceError::InputOutsideWorkspace)?;
        let relative_text = relative_slash(relative)?;
        if relative_text == ".git" {
            continue;
        }
        if relative.file_name().is_some_and(|name| name == ".git") {
            return Err(WorkspaceError::SubmoduleUnsupported);
        }
        let metadata =
            fs::symlink_metadata(&path).map_err(|_| WorkspaceError::Io("file inspect"))?;
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            if let Some(reason) = exclusion_reason(relative, true) {
                excluded.insert(relative_text, reason);
                continue;
            }
            collect_directory(git, root, &path, base, max_bytes, actual, excluded)?;
            continue;
        }
        if file_type.is_symlink() {
            let target = fs::read_link(&path).map_err(|_| WorkspaceError::Io("symlink read"))?;
            validate_link_target(relative, &target)?;
            super::paths::validate_resolved_link(root, &path)?;
            let target_text = target
                .to_str()
                .ok_or(WorkspaceError::UnsupportedFileType)?
                .to_owned();
            if let Some(reason) = exclusion_reason(relative, false) {
                excluded.insert(relative_text, reason);
                continue;
            }
            let target_bytes = target_text.as_bytes();
            let git_oid = git.hash_bytes(target_bytes, false)?;
            actual.insert(
                relative_text,
                ActualEntry {
                    mode: 0o120000,
                    kind: EntryKind::Symlink,
                    size_bytes: target_bytes.len() as u64,
                    sha256: hex::encode(Sha256::digest(target_bytes)),
                    git_oid,
                    file_path: None,
                    symlink_target: Some(target_text),
                },
            );
            continue;
        }
        if !file_type.is_file() {
            return Err(WorkspaceError::UnsupportedFileType);
        }
        if let Some(reason) = exclusion_reason(relative, false) {
            excluded.insert(relative_text, reason);
            continue;
        }
        if !base.contains_key(&relative_text) && metadata.len() > max_bytes {
            return Err(WorkspaceError::CandidateTooLarge);
        }
        if has_lfs_pointer_header(&path)? {
            return Err(WorkspaceError::LfsPointerUnresolved);
        }
        let mode = regular_git_mode(&metadata)?;
        let git_oid = git.hash_file(&path, false)?;
        let sha256 = sha256_file(&path)?;
        let current_metadata =
            fs::symlink_metadata(&path).map_err(|_| WorkspaceError::Io("file inspect"))?;
        if !current_metadata.file_type().is_file()
            || current_metadata.len() != metadata.len()
            || regular_git_mode(&current_metadata)? != mode
        {
            return Err(WorkspaceError::InvalidCandidate);
        }
        actual.insert(
            relative_text,
            ActualEntry {
                mode,
                kind: EntryKind::RegularFile,
                size_bytes: metadata.len(),
                sha256,
                git_oid,
                file_path: Some(path),
                symlink_target: None,
            },
        );
    }
    Ok(())
}

fn fingerprint_inputs(
    root: &Path,
    actual: &BTreeMap<String, ActualEntry>,
    inputs: &[String],
) -> Result<Vec<InputFingerprint>, WorkspaceError> {
    let mut result = Vec::with_capacity(inputs.len());
    for path in inputs {
        let metadata =
            fs::symlink_metadata(root.join(path)).map_err(|_| WorkspaceError::InputMissing)?;
        let item = if metadata.file_type().is_dir() {
            let prefix = format!("{path}/");
            let children = actual
                .iter()
                .filter(|(child, _)| child.starts_with(&prefix))
                .collect::<Vec<_>>();
            let mut hash = Sha256::new();
            let mut size_bytes = 0_u64;
            for (child, entry) in &children {
                hash.update(child.as_bytes());
                hash.update([0]);
                hash.update(entry.mode.to_be_bytes());
                hash.update(entry.size_bytes.to_be_bytes());
                hash.update(entry.sha256.as_bytes());
                size_bytes = size_bytes
                    .checked_add(entry.size_bytes)
                    .ok_or(WorkspaceError::CandidateTooLarge)?;
            }
            InputFingerprint {
                path: path.clone(),
                kind: InputKind::Directory,
                mode: None,
                size_bytes,
                entry_count: children.len() as u64,
                sha256: hex::encode(hash.finalize()),
            }
        } else {
            let entry = actual.get(path).ok_or(WorkspaceError::InputMissing)?;
            InputFingerprint {
                path: path.clone(),
                kind: match entry.kind {
                    EntryKind::RegularFile => InputKind::RegularFile,
                    EntryKind::Symlink => InputKind::Symlink,
                },
                mode: Some(entry.mode),
                size_bytes: entry.size_bytes,
                entry_count: 1,
                sha256: entry.sha256.clone(),
            }
        };
        result.push(item);
    }
    Ok(result)
}

fn create_binary_diff(
    root: &Path,
    workspace: &WorkspaceRecord,
    changes: &BTreeMap<String, Option<(u32, String)>>,
    max_bytes: u64,
) -> Result<Vec<u8>, WorkspaceError> {
    let index_dir = root.join("indexes");
    super::git::set_private_dir(&index_dir)?;
    let index = index_dir.join(format!(".pending-{}.index", uuid::Uuid::new_v4()));
    let git = Git::with_index(&workspace.path, &index);
    let result = (|| {
        git.run(
            &[OsStr::new("read-tree"), OsStr::new(&workspace.base_commit)],
            "read-tree",
        )?;
        let mut updates = Vec::new();
        let zero_oid = "0".repeat(if workspace.base_commit.len() == 64 {
            64
        } else {
            40
        });
        for (path, value) in changes {
            match value {
                Some((mode, oid)) => {
                    updates.extend(format!("{mode:o} {oid}\t").as_bytes());
                    updates.extend(path.as_bytes());
                    updates.push(0);
                }
                None => {
                    updates.extend(format!("0 {zero_oid}\t").as_bytes());
                    updates.extend(path.as_bytes());
                    updates.push(0);
                }
            }
        }
        if !updates.is_empty() {
            git.update_index_info(&updates)?;
        }
        let capture_limit = usize::try_from(max_bytes)
            .unwrap_or(usize::MAX)
            .min(MAX_DIFF_CAPTURE_BYTES);
        git.capture(
            &[
                OsStr::new("diff"),
                OsStr::new("--cached"),
                OsStr::new("--binary"),
                OsStr::new("--full-index"),
                OsStr::new("--no-ext-diff"),
                OsStr::new("--no-textconv"),
                OsStr::new("--no-renames"),
                OsStr::new(&workspace.base_commit),
            ],
            "diff",
            capture_limit,
        )
    })();
    let _ = fs::remove_file(&index);
    result
}

fn validate_scope_roots(workspace: &WorkspaceRecord) -> Result<(), WorkspaceError> {
    for path in &workspace.workspace.editable_paths {
        let value = path.to_str().ok_or(WorkspaceError::InvalidWorkspace)?;
        let relative =
            validate_relative_path(value).map_err(|_| WorkspaceError::InvalidWorkspace)?;
        let mut candidate = workspace.path.join(&relative);
        while !candidate.exists() {
            candidate = candidate
                .parent()
                .ok_or(WorkspaceError::InvalidWorkspace)?
                .to_path_buf();
        }
        let resolved = candidate
            .canonicalize()
            .map_err(|_| WorkspaceError::InvalidWorkspace)?;
        if !resolved.starts_with(&workspace.path) {
            return Err(WorkspaceError::InputOutsideWorkspace);
        }
    }
    Ok(())
}

fn regular_git_mode(metadata: &fs::Metadata) -> Result<u32, WorkspaceError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 != 0 {
            Ok(0o100755)
        } else {
            Ok(0o100644)
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        Err(WorkspaceError::UnsupportedFileType)
    }
}

fn has_lfs_pointer_header(path: &Path) -> Result<bool, WorkspaceError> {
    let mut file = fs::File::open(path).map_err(|_| WorkspaceError::Io("file read"))?;
    let mut prefix = [0_u8; 256];
    let mut length = 0;
    while length < prefix.len() {
        match file.read(&mut prefix[length..]) {
            Ok(0) => break,
            Ok(count) => length += count,
            Err(_) => return Err(WorkspaceError::Io("file read")),
        }
    }
    let bytes = &prefix[..length];
    Ok(
        bytes.starts_with(b"version https://git-lfs.github.com/spec/v1\n")
            && bytes
                .windows(b"oid sha256:".len())
                .any(|w| w == b"oid sha256:")
            && bytes.windows(b"\nsize ".len()).any(|w| w == b"\nsize "),
    )
}

fn sha256_file(path: &Path) -> Result<String, WorkspaceError> {
    let mut file = fs::File::open(path).map_err(|_| WorkspaceError::Io("file read"))?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|_| WorkspaceError::Io("file read"))?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(hex::encode(digest.finalize()))
}

fn read_file_limited(path: &Path, max_bytes: u64) -> Result<Vec<u8>, WorkspaceError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| WorkspaceError::Io("file inspect"))?;
    if !metadata.file_type().is_file() || metadata.len() > max_bytes {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    let file = fs::File::open(path).map_err(|_| WorkspaceError::Io("file read"))?;
    let mut bytes = Vec::with_capacity(metadata.len().min(1024 * 1024) as usize);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| WorkspaceError::Io("file read"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    Ok(bytes)
}
