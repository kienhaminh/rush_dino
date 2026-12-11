//! Finding the local CLIs RushDino drives as backends (`codex` for images and dictation,
//! `agy` for images) and discovering installed coding agent CLIs (`codex`, `claude`, `agy`,
//! `opencode`). The server started by the macOS app inherits launchd's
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
        usage_hint: "From the repo: `codex exec --cd <repo> --sandbox workspace-write -c approval_policy=\"never\" \"<prompt>\"` (`--sandbox danger-full-access` on macOS); long runs via `background_process`; see the cli-delegation skill",
    },
    CliSpec {
        id: "claude",
        binary: "claude",
        capabilities: &["coding"],
        usage_hint: "From the repo: `claude -p \"<prompt>\" --permission-mode acceptEdits --allowedTools \"Bash,Read,Edit,Write,Glob,Grep\" --output-format json`; long runs via `background_process`; see the cli-delegation skill",
    },
    CliSpec {
        id: "agy",
        binary: "agy",
        capabilities: &["coding", "images"],
        usage_hint: "From the repo: `agy -p \"<prompt>\"`, or `generate_image` (`provider: \"antigravity\"`) for images",
    },
    CliSpec {
        id: "opencode",
        binary: "opencode",
        capabilities: &["coding"],
        usage_hint: "From the repo: `opencode run --auto \"<prompt>\"`; long runs via `background_process`; see the cli-delegation skill",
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
        Self::with_system_access(config, true)
    }

    /// Model-selection tests only run fixture CLIs. The operator may have a signed-in
    /// subscription in PATH even when a test's own account is unavailable.
    pub(crate) fn for_model_selection(config: &LocalClisConfig) -> Self {
        Self::with_system_access(config, !cfg!(any(test, feature = "test-support")))
    }

    fn with_system_access(config: &LocalClisConfig, allow_system: bool) -> Self {
        let home = config.home.clone().unwrap_or_else(|| {
            if allow_system {
                dirs::home_dir().unwrap_or_default()
            } else {
                std::env::temp_dir()
            }
        });
        let mut search_dirs = config.bin_dirs.clone();
        if config.discover_system_paths {
            if allow_system {
                if let Some(path) = std::env::var_os("PATH") {
                    search_dirs.extend(std::env::split_paths(&path));
                }
                search_dirs.extend(SYSTEM_BIN_DIRS.iter().map(PathBuf::from));
            }
            if allow_system || config.home.is_some() {
                search_dirs.extend(HOME_BIN_DIRS.iter().map(|dir| home.join(dir)));
                search_dirs.extend(nvm_bin_dirs(&home));
            }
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

    /// Any executable named `binary` in the searched folders.
    pub fn locate(&self, binary: &str) -> Option<PathBuf> {
        self.find_binary(binary)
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

const LOCAL_CLI_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(60);

struct CachedLocalCliEntry {
    config: LocalClisConfig,
    observed_at: std::time::Instant,
    probe: LocalCliProbe,
    capabilities: Vec<LocalCliCapability>,
}

/// 60s TTL cache for `LocalCliProbe` and `detect_all()` to avoid repeated filesystem walks on
/// Tokio worker threads during `GET /api/system/capabilities` and `GET /api/metrics`.
#[derive(Default)]
pub struct LocalCliCache {
    cached: std::sync::RwLock<Option<CachedLocalCliEntry>>,
}

impl LocalCliCache {
    pub fn probe(&self, config: &LocalClisConfig) -> LocalCliProbe {
        if let Some(entry) = self
            .cached
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if entry.observed_at.elapsed() < LOCAL_CLI_CACHE_TTL && entry.config == *config {
                return entry.probe.clone();
            }
        }
        self.refresh(config).0
    }

    pub fn detect_all(&self, config: &LocalClisConfig) -> Vec<LocalCliCapability> {
        if let Some(entry) = self
            .cached
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            if entry.observed_at.elapsed() < LOCAL_CLI_CACHE_TTL && entry.config == *config {
                return entry.capabilities.clone();
            }
        }
        self.refresh(config).1
    }

    /// Forgets the last probe, so the next read looks again (after a CLI was installed).
    pub fn clear(&self) {
        *self.cached.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn refresh(&self, config: &LocalClisConfig) -> (LocalCliProbe, Vec<LocalCliCapability>) {
        let mut guard = self.cached.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.as_ref() {
            if entry.observed_at.elapsed() < LOCAL_CLI_CACHE_TTL && entry.config == *config {
                return (entry.probe.clone(), entry.capabilities.clone());
            }
        }
        let probe = LocalCliProbe::from_config(config);
        let capabilities = probe.detect_all();
        *guard = Some(CachedLocalCliEntry {
            config: config.clone(),
            observed_at: std::time::Instant::now(),
            probe: probe.clone(),
            capabilities: capabilities.clone(),
        });
        (probe, capabilities)
    }
}

#[cfg(test)]
#[path = "local_cli_tests.rs"]
mod tests;
