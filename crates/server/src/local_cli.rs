//! Finding the local CLIs RushDino drives as backends: Codex for images and dictation, and
//! Antigravity (`agy`) for images. The server started by the macOS app inherits launchd's minimal
//! `PATH`, so the usual install directories are searched too.
use std::path::{Path, PathBuf};

use rushdino_common::config::LocalClisConfig;

const SYSTEM_BIN_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];
const HOME_BIN_DIRS: &[&str] = &[
    ".local/bin",
    ".npm-global/bin",
    ".bun/bin",
    ".volta/bin",
    ".cargo/bin",
];

/// Where to look for local CLIs, and the user home they run under.
#[derive(Debug, Clone)]
pub struct LocalCliProbe {
    pub home: PathBuf,
    pub search_dirs: Vec<PathBuf>,
}

impl LocalCliProbe {
    pub fn from_config(config: &LocalClisConfig) -> Self {
        let home = config
            .home
            .clone()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let mut search_dirs = config.bin_dirs.clone();
        if let Some(path) = std::env::var_os("PATH") {
            search_dirs.extend(std::env::split_paths(&path));
        }
        search_dirs.extend(SYSTEM_BIN_DIRS.iter().map(PathBuf::from));
        search_dirs.extend(HOME_BIN_DIRS.iter().map(|dir| home.join(dir)));
        search_dirs.extend(nvm_bin_dirs(&home));
        let mut seen = std::collections::HashSet::new();
        search_dirs.retain(|dir| seen.insert(dir.clone()));
        Self { home, search_dirs }
    }

    /// The Codex CLI, used for image generation and dictation.
    pub fn locate_codex(&self) -> Option<PathBuf> {
        self.find_binary("codex")
    }

    /// The Antigravity CLI, used for image generation.
    pub fn locate_antigravity(&self) -> Option<PathBuf> {
        self.find_binary("agy")
    }

    fn find_binary(&self, name: &str) -> Option<PathBuf> {
        self.search_dirs
            .iter()
            .map(|dir| dir.join(name))
            .find(|candidate| is_executable(candidate))
    }
}

fn nvm_bin_dirs(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path().join("bin"))
        .collect();
    dirs.sort();
    dirs.reverse();
    dirs
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
