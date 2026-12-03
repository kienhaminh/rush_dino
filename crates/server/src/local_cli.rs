//! Finding the local CLIs RushDino drives as backends (`codex` for images and dictation,
//! `agy` for images) and discovering installed CLI work tools (`codex`, `claude`, `agy`,
//! `opencode`, `gh`, `git`, `ffmpeg`). The server started by the macOS app inherits launchd's
//! minimal `PATH`, so the usual install directories are searched too.
use std::path::{Path, PathBuf};

use rushdino_common::config::LocalClisConfig;
use serde::Serialize;

const SYSTEM_BIN_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];
const HOME_BIN_DIRS: &[&str] = &[
    ".local/bin",
    ".opencode/bin",
    ".gemini/bin",
    ".gemini/antigravity-cli/bin",
    ".npm-global/bin",
    ".bun/bin",
    ".volta/bin",
    ".cargo/bin",
];

struct CliSpec {
    id: &'static str,
    binary: &'static str,
    capabilities: &'static [&'static str],
    usage_hint: &'static str,
}

const KNOWN_CLIS: &[CliSpec] = &[
    CliSpec {
        id: "codex",
        binary: "codex",
        capabilities: &["coding", "images", "dictation"],
        usage_hint: "Run bounded coding tasks via `codex exec \"<prompt>\"` or `background_process`",
    },
    CliSpec {
        id: "claude",
        binary: "claude",
        capabilities: &["coding"],
        usage_hint: "Run bounded coding tasks via `claude -p \"<prompt>\"` or `background_process`",
    },
    CliSpec {
        id: "agy",
        binary: "agy",
        capabilities: &["coding", "images"],
        usage_hint: "Run Antigravity CLI workflows via `agy` or `generate_image` (`backend: \"antigravity\"`)",
    },
    CliSpec {
        id: "opencode",
        binary: "opencode",
        capabilities: &["coding"],
        usage_hint: "Run OpenCode CLI coding tasks via `opencode run \"<prompt>\"` or `background_process`",
    },
    CliSpec {
        id: "gh",
        binary: "gh",
        capabilities: &["github", "issues", "pull_requests"],
        usage_hint: "Inspect repositories, issues, and pull requests via `gh`",
    },
    CliSpec {
        id: "git",
        binary: "git",
        capabilities: &["vcs", "diff", "history"],
        usage_hint: "Inspect repository status, branches, diffs, and history via `git`",
    },
    CliSpec {
        id: "ffmpeg",
        binary: "ffmpeg",
        capabilities: &["media", "audio", "video"],
        usage_hint: "Inspect, transcode, and extract audio or video streams via `ffmpeg`",
    },
];

/// Structured discovery entry for one known local CLI binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCliCapability {
    pub id: &'static str,
    pub binary: &'static str,
    pub available: bool,
    pub path: Option<String>,
    pub capabilities: &'static [&'static str],
    pub usage_hint: &'static str,
}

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
        if config.discover_system_paths {
            if let Some(path) = std::env::var_os("PATH") {
                search_dirs.extend(std::env::split_paths(&path));
            }
            search_dirs.extend(SYSTEM_BIN_DIRS.iter().map(PathBuf::from));
            search_dirs.extend(HOME_BIN_DIRS.iter().map(|dir| home.join(dir)));
            search_dirs.extend(nvm_bin_dirs(&home));
        }
        let mut seen = std::collections::HashSet::new();
        search_dirs.retain(|dir| seen.insert(dir.clone()));
        Self { home, search_dirs }
    }

    /// The Codex CLI, used for image generation and dictation.
    pub fn locate_codex(&self) -> Option<PathBuf> {
        self.find_binary("codex")
    }

    /// The Claude Code CLI.
    pub fn locate_claude(&self) -> Option<PathBuf> {
        self.find_binary("claude")
    }

    /// The Antigravity CLI, used for image generation and headless `acp` runs.
    pub fn locate_antigravity(&self) -> Option<PathBuf> {
        self.find_binary("agy")
    }

    /// The OpenCode CLI.
    pub fn locate_opencode(&self) -> Option<PathBuf> {
        self.find_binary("opencode")
    }

    /// Probe all supported local CLIs and return their structured capability metadata.
    pub fn detect_all(&self) -> Vec<LocalCliCapability> {
        KNOWN_CLIS
            .iter()
            .map(|spec| {
                let path = self.find_binary(spec.binary);
                LocalCliCapability {
                    id: spec.id,
                    binary: spec.binary,
                    available: path.is_some(),
                    path: path.map(|found| found.to_string_lossy().into_owned()),
                    capabilities: spec.capabilities,
                    usage_hint: spec.usage_hint,
                }
            })
            .collect()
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

#[cfg(test)]
#[path = "local_cli_tests.rs"]
mod tests;
