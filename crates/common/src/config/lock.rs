use std::{
    fs::{self, File, OpenOptions},
    path::Path,
};

use crate::Result;

/// Holds the cross-process configuration lock until dropped.
pub struct ConfigLock(File);

/// Lock the stable sidecar before loading and saving a configuration.
pub fn lock_config(config_path: &Path) -> Result<ConfigLock> {
    let path = config_path.with_extension("lock");
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock()?;
    Ok(ConfigLock(file))
}

impl Drop for ConfigLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
#[path = "lock_tests.rs"]
mod tests;
