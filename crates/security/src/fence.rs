//! What a bot's shell may change and reach (sandbox plan GĐ2): the turn's folders, temp and
//! tool caches are writable, everything else is read-only, and direct network connections are
//! held to the machine itself so tools reach the internet only through the server's egress
//! proxy. The OS guards ([`crate::shell_guard`] on macOS, `crate::landlock_guard` on Linux)
//! enforce it.
use std::path::{Path, PathBuf};

/// The writable folders and network reach of one bot command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    /// Folders and files the command may create, change and remove. Paths that do not exist
    /// yet are kept: a cache folder a tool creates on first use stays writable once it does.
    pub writable: Vec<PathBuf>,
    /// Direct outbound TCP is held to loopback (macOS) or to unprivileged ports (Linux), so
    /// HTTP(S) leaves the machine only through the egress proxy on 127.0.0.1.
    pub proxied_network: bool,
}

impl Fence {
    /// The guard as it was before GĐ2: the whole disk writable but the protected paths, and
    /// the network open. Used when no turn folders are known.
    pub fn open() -> Self {
        Self {
            writable: vec![PathBuf::from("/")],
            proxied_network: false,
        }
    }

    /// Whether the whole disk is writable.
    pub fn writes_anywhere(&self) -> bool {
        self.writable.iter().any(|path| path.parent().is_none())
    }

    /// Whether `path` (absolute, real) lies inside a writable root.
    pub fn allows_write(&self, path: &Path) -> bool {
        self.writable.iter().any(|root| path.starts_with(root))
    }
}

/// Caches and stores of toolchains and package managers under the operator's home, writable by
/// every bot command: builds and installs write there wherever the project is.
pub const TOOL_CACHES: [&str; 20] = [
    ".cache",
    "Library/Caches",
    "Library/Developer",
    "Library/org.swift.swiftpm",
    ".cargo",
    ".rustup",
    ".npm",
    ".npm-global",
    ".pnpm-store",
    "Library/pnpm",
    ".local/share/pnpm",
    ".yarn",
    ".bun",
    ".deno",
    "go",
    ".gradle",
    ".m2",
    ".cocoapods",
    ".local/share/uv",
    ".swiftpm",
];

/// State folders of the coding CLIs bots run from their shell (`codex exec`, `claude -p`,
/// `opencode run`, `agy`): sessions, logs, caches and refreshed sign-ins are written there.
/// Their configuration inside stays read-only ([`CLI_CONFIG`]).
pub const CLI_STATE: [&str; 6] = [
    ".codex",
    ".claude",
    ".gemini",
    ".config/opencode",
    ".local/share/opencode",
    ".local/state/opencode",
];

/// Files next to the CLI state folders that the CLIs rewrite as they run (Claude Code's
/// `~/.claude.json` and its backups); matched by name prefix.
pub const CLI_STATE_FILES: [&str; 1] = [".claude.json"];

/// What the coding CLIs read as instructions, hooks, tools or settings. A bot command writing
/// one would reach the operator's own sessions outside the sandbox, so they stay read-only.
pub const CLI_CONFIG: [&str; 26] = [
    ".codex/config.toml",
    ".codex/AGENTS.md",
    ".codex/AGENTS.override.md",
    ".codex/rules",
    ".codex/prompts",
    ".codex/skills",
    ".codex/hooks.json",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".claude/CLAUDE.md",
    ".claude/hooks",
    ".claude/agents",
    ".claude/commands",
    ".claude/skills",
    ".claude/plugins",
    ".gemini/settings.json",
    ".gemini/GEMINI.md",
    ".gemini/config",
    ".gemini/extensions",
    ".config/opencode/opencode.json",
    ".config/opencode/opencode.jsonc",
    ".config/opencode/AGENTS.md",
    ".config/opencode/agent",
    ".config/opencode/command",
    ".config/opencode/plugin",
    ".config/opencode/plugins",
];

/// Folders under `user_home` every bot command may write: [`TOOL_CACHES`] and [`CLI_STATE`].
pub fn home_roots(user_home: &Path) -> Vec<PathBuf> {
    TOOL_CACHES
        .iter()
        .chain(&CLI_STATE)
        .map(|entry| user_home.join(entry))
        .collect()
}

/// Paths under `user_home` that stay read-only inside the writable [`CLI_STATE`] folders.
pub fn cli_config(user_home: &Path) -> Vec<PathBuf> {
    CLI_CONFIG
        .iter()
        .map(|entry| user_home.join(entry))
        .collect()
}

/// `path` as the OS guard sees it: symlinks resolved for the part that exists, the rest kept.
/// `None` for a relative path or one that leads nowhere real.
pub fn real(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    if let Ok(resolved) = path.canonicalize() {
        return Some(resolved);
    }
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        missing.push(existing.file_name()?.to_owned());
        existing = existing.parent()?;
        if let Ok(resolved) = existing.canonicalize() {
            let mut path = resolved;
            for part in missing.iter().rev() {
                if part == ".." || part == "." {
                    return None;
                }
                path.push(part);
            }
            return Some(path);
        }
    }
}

#[cfg(test)]
#[path = "fence_tests.rs"]
mod tests;
