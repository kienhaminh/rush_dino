//! Process-held workflow dispatch ownership.
use rushdino_common::{AppError, Result};
use std::{
    fs::{File, OpenOptions, TryLockError},
    path::Path,
};

/// Never delete these files: replacing the inode would bypass another owner's lock.
pub(super) struct DispatchOwnership {
    _files: Vec<File>,
}

impl DispatchOwnership {
    /// Exclusive per home and per database, so two servers never dispatch the same graphs.
    pub(super) fn acquire_graph(home: &Path, database: &Path) -> Result<Self> {
        const LOCK_NAME: &str = ".workflow-dispatcher.lock";
        std::fs::create_dir_all(home)?;
        let mut paths = vec![home.canonicalize()?.join(LOCK_NAME)];
        // Also exclude a second config home that points at the same database.
        if database != Path::new(":memory:") {
            let canonical = database.canonicalize()?;
            let mut name = canonical.as_os_str().to_os_string();
            name.push(LOCK_NAME);
            paths.push(name.into());
        }
        paths.sort();
        paths.dedup();
        let mut files = Vec::new();
        for path in paths {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            match file.try_lock() {
                Ok(()) => files.push(file),
                Err(TryLockError::WouldBlock) => {
                    return Err(AppError::Validation(
                        "workflow dispatcher is owned by another server".into(),
                    ));
                }
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Ok(Self { _files: files })
    }
}
