//! Private immutable candidate publication; the DB pins the digest before any read.
use super::{
    paths::{validate_link_target, validate_relative_path},
    validate_opaque_id, CandidateManifest, EntryKind, FileChange, WorkspaceError,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
};
const HARD_LIMIT: u64 = 64 * 1024 * 1024;

pub(super) fn digest(manifest: &CandidateManifest) -> Result<String, WorkspaceError> {
    let mut unsigned = manifest.clone();
    unsigned.digest.clear();
    let bytes = serde_json::to_vec(&unsigned).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

pub(super) fn publish(root: &Path, manifest: &CandidateManifest) -> Result<(), WorkspaceError> {
    validate(manifest)?;
    let bytes = serde_json::to_vec(manifest).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    if bytes.len() as u64 > manifest.context.max_bytes.min(HARD_LIMIT) {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    let directory = root.join("manifests");
    super::git::set_private_dir(&directory)?;
    let destination = directory.join(format!("{}.json", manifest.candidate_id));
    let pending = directory.join(format!(".pending-{}", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&pending)
        .map_err(|_| WorkspaceError::Io("file write"))?;
    file.write_all(&bytes)
        .map_err(|_| WorkspaceError::Io("file write"))?;
    file.sync_all()
        .map_err(|_| WorkspaceError::Io("file write"))?;
    drop(file);
    match fs::hard_link(&pending, &destination) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if read_bytes(&destination)? != bytes {
                let _ = fs::remove_file(&pending);
                return Err(WorkspaceError::CandidateConflict);
            }
        }
        Err(_) => {
            let _ = fs::remove_file(&pending);
            return Err(WorkspaceError::Io("file write"));
        }
    }
    let _ = fs::remove_file(pending);
    fs::File::open(directory)
        .and_then(|f| f.sync_all())
        .map_err(|_| WorkspaceError::Io("file write"))?;
    Ok(())
}

pub(super) fn read_blocking(
    root: &Path,
    id: &str,
    expected: &str,
) -> Result<CandidateManifest, WorkspaceError> {
    valid_id(id)?;
    if !valid_hash(expected) {
        return Err(WorkspaceError::CandidateCorrupt);
    }
    let bytes = read_bytes(&root.join("manifests").join(format!("{id}.json")))?;
    let manifest: CandidateManifest =
        serde_json::from_slice(&bytes).map_err(|_| WorkspaceError::CandidateCorrupt)?;
    if manifest.candidate_id != id || manifest.digest != expected {
        return Err(WorkspaceError::CandidateDigestMismatch);
    }
    if bytes.len() as u64 > manifest.context.max_bytes.min(HARD_LIMIT) {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    validate(&manifest)?;
    Ok(manifest)
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, WorkspaceError> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            WorkspaceError::CandidateMissing
        } else {
            WorkspaceError::CandidateCorrupt
        }
    })?;
    if !metadata.is_file() || metadata.len() > HARD_LIMIT {
        return Err(WorkspaceError::CandidateCorrupt);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .map_err(|_| WorkspaceError::CandidateCorrupt)?;
    let mut bytes = Vec::new();
    file.take(HARD_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| WorkspaceError::CandidateCorrupt)?;
    if bytes.len() as u64 > HARD_LIMIT {
        return Err(WorkspaceError::CandidateTooLarge);
    }
    Ok(bytes)
}
fn validate(m: &CandidateManifest) -> Result<(), WorkspaceError> {
    valid_id(&m.candidate_id)?;
    if m.schema_version != 1
        || !m.context.processes_stopped
        || m.context.max_bytes == 0
        || !valid_hash(&m.digest)
        || digest(m)? != m.digest
        || !matches!(m.base_commit.len(), 40 | 64)
        || !m.base_commit.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(WorkspaceError::CandidateCorrupt);
    }
    for id in [
        &m.workspace_id,
        &m.context.owner_id,
        &m.context.work_id,
        &m.context.revision_id,
        &m.context.run_id,
        &m.context.attempt_id,
        &m.context.node_id,
    ] {
        validate_opaque_id(id)?;
    }
    decode_hex(&m.diff_hex)?;
    let mut paths = BTreeSet::new();
    for f in &m.files {
        let path = validate_relative_path(&f.path)?;
        if !paths.insert(&f.path) {
            return Err(WorkspaceError::CandidateCorrupt);
        }
        if f.change == FileChange::Deleted {
            if f.content_hex.is_some() || f.symlink_target.is_some() || f.mode.is_some() {
                return Err(WorkspaceError::CandidateCorrupt);
            }
            continue;
        }
        let bytes = match f.kind {
            EntryKind::RegularFile => {
                if f.symlink_target.is_some() {
                    return Err(WorkspaceError::CandidateCorrupt);
                }
                decode_hex(
                    f.content_hex
                        .as_deref()
                        .ok_or(WorkspaceError::CandidateCorrupt)?,
                )?
            }
            EntryKind::Symlink => {
                if f.content_hex.is_some() {
                    return Err(WorkspaceError::CandidateCorrupt);
                }
                let target = f
                    .symlink_target
                    .as_ref()
                    .ok_or(WorkspaceError::CandidateCorrupt)?;
                validate_link_target(&path, Path::new(target))?;
                target.as_bytes().to_vec()
            }
        };
        if bytes.len() as u64 != f.size_bytes
            || f.sha256.as_deref() != Some(hex::encode(Sha256::digest(&bytes)).as_str())
            || f.mode.is_none()
        {
            return Err(WorkspaceError::CandidateCorrupt);
        }
    }
    for f in &m.declared_input_fingerprints {
        validate_relative_path(&f.path)?;
        if !valid_hash(&f.sha256) {
            return Err(WorkspaceError::CandidateCorrupt);
        }
    }
    for path in &m.declared_inputs {
        validate_relative_path(path)?;
    }
    for excluded in &m.excluded_paths {
        validate_relative_path(&excluded.path)?;
    }
    Ok(())
}
fn valid_id(id: &str) -> Result<(), WorkspaceError> {
    if uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
        Ok(())
    } else {
        Err(WorkspaceError::InvalidId)
    }
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn decode_hex(value: &str) -> Result<Vec<u8>, WorkspaceError> {
    hex::decode(value).map_err(|_| WorkspaceError::CandidateCorrupt)
}
