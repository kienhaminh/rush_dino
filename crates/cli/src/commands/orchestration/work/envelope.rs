use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, Result};

const MAX_ENVELOPE_BYTES: u64 = 65_536;

/// Retain the exact command bytes before any network request can be attempted.
pub(super) fn persist_new(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    if bytes.len() as u64 > MAX_ENVELOPE_BYTES {
        return Err(AppError::Validation("Work envelope exceeds 64 KiB".into()));
    }
    let target = absolute_path(path)?;
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| AppError::Validation("Envelope path needs a parent directory".into()))?;
    let name = target
        .file_name()
        .ok_or_else(|| AppError::Validation("Envelope path needs a file name".into()))?;
    fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    let retained = parent.join(name);

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&retained).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::Validation(format!(
                "Envelope destination already exists: {}",
                retained.display()
            ))
        } else {
            error.into()
        }
    })?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    sync_parent(&parent)?;
    Ok(retained)
}

/// Load only a regular, bounded file and return its original bytes unchanged.
pub(super) fn read_retained(path: &Path) -> Result<(PathBuf, Vec<u8>)> {
    let target = absolute_path(path)?;
    let metadata = fs::symlink_metadata(&target)
        .map_err(|_| AppError::Validation("Cannot read retained Work envelope".into()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(AppError::Validation(
            "Envelope path must be a regular file, not a symlink".into(),
        ));
    }
    if metadata.len() > MAX_ENVELOPE_BYTES {
        return Err(AppError::Validation("Work envelope exceeds 64 KiB".into()));
    }
    let retained = target.canonicalize()?;
    let file = File::open(&retained)?;
    if !file.metadata()?.is_file() {
        return Err(AppError::Validation(
            "Envelope path must be a regular file".into(),
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_ENVELOPE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_ENVELOPE_BYTES {
        return Err(AppError::Validation("Work envelope exceeds 64 KiB".into()));
    }
    Ok((retained, bytes))
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(AppError::Validation("Envelope path cannot be empty".into()));
    }
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn sync_parent(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        match File::open(path).and_then(|directory| directory.sync_all()) {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}
