//! A Trial's directory under `<home>/trials/<trial_id>`: the copy and Trial
//! home while it runs, then only its diff artifact.
use std::{
    fs,
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, Result};

use crate::workspace_fork::{self, Diff, Fork};

pub fn trials_dir(home: &Path) -> PathBuf {
    home.join("trials")
}

pub struct TrialDir {
    root: PathBuf,
}

impl TrialDir {
    pub fn new(trials_dir: &Path, trial_id: &str) -> Self {
        Self {
            root: trials_dir.join(trial_id),
        }
    }

    pub fn copy(&self) -> PathBuf {
        self.root.join("workspace")
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn blobs(&self) -> PathBuf {
        self.root.join("artifact").join("blobs")
    }

    pub fn has_diff(&self) -> bool {
        self.diff_path().exists()
    }

    fn diff_path(&self) -> PathBuf {
        self.root.join("artifact").join("diff.json")
    }

    fn fork_path(&self) -> PathBuf {
        self.root.join("fork.json")
    }

    pub fn save_fork(&self, fork: &Fork) -> Result<()> {
        fs::write(self.fork_path(), to_json(fork)?)?;
        Ok(())
    }

    pub fn save_diff(&self, diff: &Diff) -> Result<()> {
        fs::write(self.diff_path(), to_json(diff)?)?;
        Ok(())
    }

    pub fn diff(&self) -> Result<Diff> {
        let bytes = fs::read(self.diff_path()).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => AppError::NotFound("trial diff artifact".to_owned()),
            _ => e.into(),
        })?;
        serde_json::from_slice(&bytes).map_err(|e| AppError::Agent(format!("diff decode: {e}")))
    }

    /// Removes the copy and the Trial home, keeping the artifact.
    pub fn remove_scratch(&self) {
        if let Ok(bytes) = fs::read(self.fork_path()) {
            match serde_json::from_slice::<Fork>(&bytes) {
                Ok(fork) => workspace_fork::remove(&fork),
                Err(error) => tracing::warn!(%error, "unreadable fork record"),
            }
        }
        for path in [self.copy(), self.home()] {
            remove_dir(&path);
        }
        if let Err(error) = fs::remove_file(self.fork_path()) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, "fork record removal failed");
            }
        }
    }

    pub fn remove_all(&self) {
        self.remove_scratch();
        remove_dir(&self.root);
    }
}

fn remove_dir(path: &Path) {
    if let Err(error) = fs::remove_dir_all(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %path.display(), %error, "trial directory removal failed");
        }
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|e| AppError::Agent(e.to_string()))
}
