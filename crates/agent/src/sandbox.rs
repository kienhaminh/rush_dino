//! The sandbox a bot's command runs in (sandbox plan GĐ2): the folders its turn may write
//! ([`fence_for`]), what a command ran into ([`Blocked`]), and which requests to widen it can
//! never be granted ([`refuse_path`], [`refuse_host`]).
use std::path::{Path, PathBuf};

use rushdino_security::fence::{self, Fence};

/// The fence of a command a bot runs in `workspace` (canonical): the workspace, the folders the
/// bot was granted, the git folders of the repositories among them, temp, the operator's tool
/// caches and the coding CLIs' state. `proxied_network` holds direct connections to the machine
/// itself, for a bot whose commands have an egress proxy.
pub fn fence_for(
    workspace: &Path,
    granted: &[PathBuf],
    user_home: Option<&Path>,
    proxied_network: bool,
) -> Fence {
    let mut writable = vec![workspace.to_path_buf()];
    writable.extend(granted.iter().filter_map(|path| fence::real(path)));
    let roots = writable.clone();
    for root in &roots {
        writable.extend(git_roots(root, user_home));
    }
    for temp in crate::shell_runner::temp_roots() {
        // macOS keeps a user's caches (`C/`) beside their temp folder (`T/`).
        if cfg!(target_os = "macos") && temp.file_name().is_some_and(|name| name == "T") {
            if let Some(user_dir) = temp.parent() {
                writable.push(user_dir.to_path_buf());
            }
        }
        writable.push(temp);
    }
    if let Some(user_home) = user_home {
        writable.extend(fence::home_roots(user_home));
        // Linux grants files one by one: the CLIs' state files that exist.
        if let Ok(entries) = std::fs::read_dir(user_home) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if fence::CLI_STATE_FILES
                    .iter()
                    .any(|file| name.starts_with(file))
                {
                    writable.push(entry.path());
                }
            }
        }
    }
    writable.sort();
    writable.dedup();
    Fence {
        writable,
        proxied_network,
    }
}

/// Folders git writes for the repository at or above `root` that lie outside it: the git
/// folder of a subfolder's repository, the main repository's git folder of a linked worktree,
/// and `<repo>.worktrees` beside the repository, where the `git-worktrees` skill puts task
/// worktrees. The search stops below the operator's home, so a home that is itself a
/// repository is never opened.
fn git_roots(root: &Path, user_home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for dir in root.ancestors() {
        if user_home.is_some_and(|home| home.starts_with(dir)) || dir.parent().is_none() {
            break;
        }
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            roots.push(dot_git);
            roots.extend(worktrees_beside(dir));
            break;
        }
        if dot_git.is_file() {
            let Some(git_dir) = linked_git_dir(dir, &dot_git) else {
                break;
            };
            let common = std::fs::read_to_string(git_dir.join("commondir"))
                .ok()
                .and_then(|common| fence::real(&git_dir.join(common.trim())));
            roots.push(git_dir);
            if let Some(common) = common {
                if let Some(main) = common
                    .file_name()
                    .is_some_and(|name| name == ".git")
                    .then(|| common.parent())
                    .flatten()
                {
                    roots.extend(worktrees_beside(main));
                }
                roots.push(common);
            }
            break;
        }
    }
    roots
}

/// `<parent>/<repo>.worktrees` for the repository at `repo`.
fn worktrees_beside(repo: &Path) -> Option<PathBuf> {
    let name = repo.file_name()?.to_string_lossy();
    Some(repo.parent()?.join(format!("{name}.worktrees")))
}

/// The git folder a linked worktree's `.git` file names (`gitdir: <path>`).
fn linked_git_dir(dir: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dot_git).ok()?;
    let path = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    fence::real(&dir.join(path))
}

/// What the sandbox refused a command: paths it could not write and hosts it could not reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blocked {
    pub paths: Vec<PathBuf>,
    pub hosts: Vec<String>,
}

impl Blocked {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.hosts.is_empty()
    }
}

/// Error texts a refused write leaves: Seatbelt's EPERM, Landlock's EACCES, a read-only mount.
const REFUSED_WRITE: [&str; 3] = [
    "operation not permitted",
    "permission denied",
    "read-only file system",
];
/// Lines before an error line that may name its path (Cargo's "Caused by:").
const LINES_BEFORE: usize = 3;
/// Paths reported at most.
const MAX_BLOCKED: usize = 10;

/// Paths outside `fence` that `output` reports a refused write for. A tool's error names the
/// path on its error line or a line or two above it; tokens that look like paths are resolved
/// against `cwd` and kept when the fence does not cover them.
pub fn blocked_paths(output: &str, cwd: &Path, fence: &Fence) -> Vec<PathBuf> {
    if fence.writes_anywhere() {
        return Vec::new();
    }
    let lines: Vec<&str> = output.lines().collect();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if !REFUSED_WRITE.iter().any(|marker| lower.contains(marker)) {
            continue;
        }
        for line in &lines[index.saturating_sub(LINES_BEFORE)..=index] {
            for token in path_tokens(line) {
                let path = if Path::new(token).is_absolute() {
                    PathBuf::from(token)
                } else {
                    cwd.join(token)
                };
                let Some(path) = fence::real(&path) else {
                    continue;
                };
                // The program that printed the error (`/bin/sh: 1: cannot create ...`).
                if is_program(&path) {
                    continue;
                }
                if !fence.allows_write(&path) && !found.contains(&path) {
                    found.push(path);
                }
            }
        }
        if found.len() >= MAX_BLOCKED {
            break;
        }
    }
    found.truncate(MAX_BLOCKED);
    found
}

/// Whether `path` is an existing executable file.
fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Words of `line` that look like file paths: absolute, `~`-less relative with a slash, or
/// `./`/`../` prefixed, without surrounding quotes and punctuation.
fn path_tokens(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | ','))
        .map(|token| {
            token
                .trim_start_matches(['(', '[', '<'])
                .trim_end_matches([':', ')', ']', '>', '.', ';'])
        })
        .filter(|token| {
            token.len() > 1
                && (token.starts_with('/') || token.starts_with("./") || token.starts_with("../"))
                && !token.contains("://")
        })
}

/// Why `path` (absolute, real) can never be added to a bot's fence, if it cannot: the whole
/// disk, the operator's home or a folder above it, the runtime home or a folder above it, its
/// private state, or a credential store.
pub fn refuse_path(path: &Path, runtime_home: &Path, user_home: Option<&Path>) -> Option<String> {
    if path.parent().is_none() {
        return Some("the whole disk cannot be opened".to_owned());
    }
    if let Some(user_home) = user_home {
        if user_home.starts_with(path) {
            return Some("the operator's home folder cannot be opened whole".to_owned());
        }
        for store in rushdino_security::shell_guard::credential_stores(user_home) {
            if path.starts_with(&store) || store.starts_with(path) {
                return Some(format!("{} holds credentials", store.display()));
            }
        }
        for config in fence::cli_config(user_home) {
            if path.starts_with(&config) || config.starts_with(path) {
                return Some(format!(
                    "{} configures a coding CLI outside the sandbox",
                    config.display()
                ));
            }
        }
    }
    let runtime_home = fence::real(runtime_home).unwrap_or_else(|| runtime_home.to_path_buf());
    if runtime_home.starts_with(path) {
        return Some("RushDino's runtime home cannot be opened".to_owned());
    }
    if path.starts_with(&runtime_home) {
        let work = rushdino_common::init::work_dir(&runtime_home);
        if !path.starts_with(&work) {
            return Some("RushDino's own state cannot be opened".to_owned());
        }
    }
    None
}

/// `raw` as a host grant: lower case without a scheme, port, path or trailing dot; `Err` with why
/// it cannot be granted (empty, an address in a private range, a wildcard over a whole
/// top-level domain).
pub fn normalize_host(raw: &str) -> Result<String, String> {
    let mut text = raw.trim().to_ascii_lowercase();
    if let Some((_, rest)) = text.split_once("://") {
        text = rest.to_owned();
    }
    let authority = text.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else if authority.matches(':').count() == 1 {
        authority.split(':').next().unwrap_or_default()
    } else {
        authority
    };
    let host = host.trim_end_matches('.').to_owned();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err("no host named".to_owned());
    }
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        if rushdino_security::validation::is_private_ip(address) {
            return Err(format!("{host} is a private address, which stays blocked"));
        }
    }
    if let Some(domain) = host.strip_prefix("*.") {
        if !domain.contains('.') {
            return Err(format!("{host} covers a whole top-level domain"));
        }
    }
    Ok(host)
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
