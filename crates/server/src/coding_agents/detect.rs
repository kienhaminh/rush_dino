//! Detection of coding-agent CLIs installed on this machine.
//!
//! Credentials are checked by presence only; their contents are never read.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::config::CodingAgentsConfig;
use serde::Serialize;
use tokio::process::Command;

const VERSION_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_VERSION_LEN: usize = 80;

struct AgentSpec {
    id: &'static str,
    name: &'static str,
    binaries: &'static [&'static str],
    credential_files: &'static [&'static str],
    keychain_services: &'static [&'static str],
}

const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        id: "claude-code",
        name: "Claude Code",
        binaries: &["claude"],
        credential_files: &[".claude/.credentials.json"],
        keychain_services: &["Claude Code-credentials"],
    },
    AgentSpec {
        id: "codex",
        name: "Codex CLI",
        binaries: &["codex"],
        credential_files: &[".codex/auth.json"],
        keychain_services: &[],
    },
    AgentSpec {
        id: "gemini-cli",
        name: "Gemini CLI",
        binaries: &["gemini"],
        credential_files: &[".gemini/oauth_creds.json"],
        keychain_services: &["gemini-cli-oauth"],
    },
    AgentSpec {
        id: "cursor-agent",
        name: "Cursor Agent",
        binaries: &["cursor-agent"],
        credential_files: &[".config/cursor/auth.json"],
        keychain_services: &["cursor-access-token", "cursor-api-key"],
    },
    AgentSpec {
        id: "opencode",
        name: "OpenCode",
        binaries: &["opencode"],
        credential_files: &[".local/share/opencode/auth.json"],
        keychain_services: &[],
    },
    AgentSpec {
        id: "pi",
        name: "Pi",
        binaries: &["pi"],
        credential_files: &[".pi/agent/auth.json"],
        keychain_services: &[],
    },
];

const SYSTEM_BIN_DIRS: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin"];
const HOME_BIN_DIRS: &[&str] = &[
    ".local/bin",
    ".claude/local",
    ".opencode/bin",
    ".npm-global/bin",
    ".bun/bin",
    ".volta/bin",
    ".cargo/bin",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CodingAgentState {
    NotInstalled,
    SignedOut,
    Connected,
}

#[derive(Debug, Clone, Serialize)]
pub struct CodingAgentStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub status: CodingAgentState,
    pub path: Option<String>,
    pub version: Option<String>,
}

/// Where to look for agents. The server process started by the macOS app
/// inherits launchd's minimal `PATH`, so common install dirs are added.
#[derive(Debug, Clone)]
pub struct CodingAgentProbe {
    pub home: PathBuf,
    pub search_dirs: Vec<PathBuf>,
    pub keychain: bool,
}

impl CodingAgentProbe {
    pub fn from_config(config: &CodingAgentsConfig) -> Self {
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
        Self {
            home,
            search_dirs,
            keychain: cfg!(target_os = "macos"),
        }
    }

    /// Executable for a known agent id, e.g. `claude-code`.
    pub fn locate(&self, id: &str) -> Option<PathBuf> {
        let spec = AGENTS.iter().find(|spec| spec.id == id)?;
        self.find_binary(spec.binaries)
    }

    pub(crate) fn locate_antigravity(&self) -> Option<PathBuf> {
        self.find_binary(&["agy"])
    }

    /// `PATH` for agent processes, so their own tools resolve like in a shell.
    pub fn child_path(&self) -> OsString {
        std::env::join_paths(self.search_dirs.iter().filter(|dir| dir.is_dir())).unwrap_or_default()
    }

    pub async fn detect(&self) -> Vec<CodingAgentStatus> {
        futures::future::join_all(AGENTS.iter().map(|spec| self.detect_one(spec))).await
    }

    /// Ids of the agents that are installed and signed in, which a session can start.
    pub async fn connected(&self) -> Vec<String> {
        self.detect()
            .await
            .into_iter()
            .filter(|agent| agent.status == CodingAgentState::Connected)
            .map(|agent| agent.id.to_owned())
            .collect()
    }

    async fn detect_one(&self, spec: &AgentSpec) -> CodingAgentStatus {
        let Some(path) = self.find_binary(spec.binaries) else {
            return CodingAgentStatus {
                id: spec.id,
                name: spec.name,
                status: CodingAgentState::NotInstalled,
                path: None,
                version: None,
            };
        };
        let (version, status) = tokio::join!(binary_version(&path), self.auth_state(spec));
        CodingAgentStatus {
            id: spec.id,
            name: spec.name,
            status,
            path: Some(path.display().to_string()),
            version,
        }
    }

    fn find_binary(&self, names: &[&str]) -> Option<PathBuf> {
        self.search_dirs
            .iter()
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .find(|candidate| is_executable(candidate))
    }

    async fn auth_state(&self, spec: &AgentSpec) -> CodingAgentState {
        if spec
            .credential_files
            .iter()
            .any(|file| self.home.join(file).is_file())
        {
            return CodingAgentState::Connected;
        }
        if self.keychain {
            for service in spec.keychain_services {
                if keychain_item_exists(service).await {
                    return CodingAgentState::Connected;
                }
            }
        }
        CodingAgentState::SignedOut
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

async fn run_quiet(command: &mut Command) -> Option<std::process::Output> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    tokio::time::timeout(VERSION_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()
}

async fn binary_version(path: &Path) -> Option<String> {
    let output = run_quiet(Command::new(path).arg("--version")).await?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(MAX_VERSION_LEN).collect())
}

async fn keychain_item_exists(service: &str) -> bool {
    run_quiet(Command::new("/usr/bin/security").args(["find-generic-password", "-s", service]))
        .await
        .is_some_and(|output| output.status.success())
}
