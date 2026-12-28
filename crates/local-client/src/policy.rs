//! Local execution policy: blocks sensitive credential paths, enforces size/output
//! limits, and validates shell commands before execution.

use std::path::{Component, Path, PathBuf};

pub const DEFAULT_MAX_READ_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_MAX_WRITE_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_GREP_FILE_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_MAX_SHELL_OUTPUT_BYTES: usize = 64 * 1024;
pub const DEFAULT_SHELL_TIMEOUT_SECS: u64 = 120;
pub const MAX_SHELL_TIMEOUT_SECS: u64 = 3600;

const RUNTIME_PRIVATE: [&str; 14] = [
    "credentials.toml",
    "config.toml",
    "config.tmp",
    "config.lock",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
    "updates",
    "state-transfer",
    "tls",
    "tmp",
    "backups",
];

const USER_CREDENTIAL_STORES: [&str; 29] = [
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".azure",
    ".config/gh",
    ".config/gcloud",
    ".netrc",
    ".git-credentials",
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".gemini/oauth_creds.json",
    ".local/share/opencode/auth.json",
    "Library/Keychains",
    "Library/Cookies",
    "Library/Safari",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Arc",
    "Library/Application Support/Firefox",
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".mozilla",
    ".var/app/com.google.Chrome",
    ".var/app/org.chromium.Chromium",
];

const SKIP_SEARCH_DIRS: [&str; 6] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
];

#[derive(Debug, Clone)]
pub struct LocalPolicy {
    pub home_dir: Option<PathBuf>,
    pub rushdino_home: Option<PathBuf>,
    pub max_read_bytes: u64,
    pub max_write_bytes: usize,
    pub max_grep_file_bytes: u64,
    pub max_shell_output_bytes: usize,
    pub default_shell_timeout_secs: u64,
    pub max_shell_timeout_secs: u64,
}

impl Default for LocalPolicy {
    fn default() -> Self {
        let home_dir = dirs::home_dir();
        let rushdino_home = resolve_rushdino_home(home_dir.as_deref());
        Self {
            home_dir,
            rushdino_home,
            max_read_bytes: DEFAULT_MAX_READ_BYTES,
            max_write_bytes: DEFAULT_MAX_WRITE_BYTES,
            max_grep_file_bytes: DEFAULT_MAX_GREP_FILE_BYTES,
            max_shell_output_bytes: DEFAULT_MAX_SHELL_OUTPUT_BYTES,
            default_shell_timeout_secs: DEFAULT_SHELL_TIMEOUT_SECS,
            max_shell_timeout_secs: MAX_SHELL_TIMEOUT_SECS,
        }
    }
}

impl LocalPolicy {
    pub fn with_homes(home_dir: Option<PathBuf>, rushdino_home: Option<PathBuf>) -> Self {
        Self {
            home_dir,
            rushdino_home,
            ..Self::default()
        }
    }

    pub fn expand_path(&self, raw: &str) -> Result<PathBuf, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err("Invalid file path".to_owned());
        }
        let expanded = if trimmed == "~" {
            self.home_dir
                .as_deref()
                .ok_or_else(|| "Home directory is unavailable".to_owned())?
                .to_path_buf()
        } else if let Some(rest) = trimmed.strip_prefix("~/") {
            self.home_dir
                .as_deref()
                .ok_or_else(|| "Home directory is unavailable".to_owned())?
                .join(rest)
        } else {
            PathBuf::from(trimmed)
        };
        if !expanded.is_absolute() {
            return Err(format!(
                "Local path must be absolute or start with ~/: {raw}"
            ));
        }
        Ok(normalize_lexical(&expanded))
    }

    pub fn is_sensitive_path(&self, path: &Path) -> bool {
        let home = self.home_dir.as_deref();
        let rd = self.rushdino_home.as_deref();
        if is_sensitive_single_path(path, home, rd) {
            return true;
        }
        let resolved = resolve_with_existing_ancestor(path);
        is_sensitive_single_path(&resolved, home, rd)
    }

    pub fn check_path_allowed(&self, path: &Path) -> Result<(), String> {
        if self.is_sensitive_path(path) {
            return Err(
                "Access denied: this file contains private credentials or protected runtime state."
                    .to_owned(),
            );
        }
        Ok(())
    }

    pub fn should_skip_search_dir(&self, entry_path: &Path) -> bool {
        entry_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| SKIP_SEARCH_DIRS.contains(&name))
    }

    pub fn check_shell_command(
        &self,
        command: &str,
        cwd: Option<&str>,
    ) -> Result<Option<PathBuf>, String> {
        if command.trim().is_empty() {
            return Err("command is required".to_owned());
        }
        if command.contains('\0') {
            return Err("command contains invalid null byte".to_owned());
        }
        let resolved_cwd = match cwd.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let path = self.expand_path(raw)?;
                self.check_path_allowed(&path)?;
                if !path.is_dir() {
                    return Err(format!("cwd is not a directory: {}", path.display()));
                }
                Some(path)
            }
            None => None,
        };
        Ok(resolved_cwd)
    }
}

fn resolve_rushdino_home(home: Option<&Path>) -> Option<PathBuf> {
    for var in ["RUSHDINO_HOME", "RUSH_DINO_HOME"] {
        if let Some(val) = std::env::var_os(var) {
            let trimmed = val.to_string_lossy();
            let trimmed = trimmed.trim();
            if !trimmed.is_empty() {
                let candidate = PathBuf::from(trimmed);
                if candidate.is_absolute() {
                    return Some(candidate);
                }
            }
        }
    }
    home.map(|h| h.join(".rushdino"))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            _ => out.push(comp.as_os_str()),
        }
    }
    out
}

fn resolve_with_existing_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = path.canonicalize() {
        return canon;
    }
    let mut existing = path;
    let mut rest = Vec::new();
    while !existing.exists() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            return path.to_path_buf();
        };
        rest.push(name.to_os_string());
        existing = parent;
    }
    let Ok(mut resolved) = existing.canonicalize() else {
        return path.to_path_buf();
    };
    for name in rest.into_iter().rev() {
        resolved.push(name);
    }
    resolved
}

fn is_credentials_filename(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name == "credentials.toml"
        || name == ".env"
        || name == "id_rsa"
        || name == "id_ed25519"
        || name == "id_ecdsa"
        || name == "id_dsa"
    {
        return true;
    }
    if let Some(suffix) = name.strip_prefix(".env.") {
        return !matches!(suffix, "example" | "sample" | "template");
    }
    false
}

fn is_sensitive_single_path(
    candidate: &Path,
    home: Option<&Path>,
    rushdino_home: Option<&Path>,
) -> bool {
    if is_credentials_filename(candidate) {
        return true;
    }
    for sys_path in ["/etc/shadow", "/etc/master.passwd", "/etc/sudoers"] {
        let sys = Path::new(sys_path);
        if candidate == sys || candidate.starts_with(sys) {
            return true;
        }
    }
    if let Some(rd_home) = rushdino_home {
        let rd_canon = resolve_with_existing_ancestor(rd_home);
        for entry in RUNTIME_PRIVATE {
            let p1 = rd_home.join(entry);
            let p2 = rd_canon.join(entry);
            if candidate == p1
                || candidate.starts_with(&p1)
                || candidate == p2
                || candidate.starts_with(&p2)
            {
                return true;
            }
        }
    }
    if let Some(h) = home {
        let h_canon = resolve_with_existing_ancestor(h);
        for entry in USER_CREDENTIAL_STORES {
            let p1 = h.join(entry);
            let p2 = h_canon.join(entry);
            if candidate == p1
                || candidate.starts_with(&p1)
                || candidate == p2
                || candidate.starts_with(&p2)
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sensitive_guard_blocks_credentials_and_symlinks_but_allows_env_example() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let rd_home = home.join(".rushdino");
        let project = home.join("Code/App");
        fs::create_dir_all(&rd_home).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(home.join(".aws")).unwrap();

        fs::write(project.join(".env"), "SECRET=1").unwrap();
        fs::write(project.join(".env.local"), "SECRET=2").unwrap();
        fs::write(project.join(".env.example"), "SECRET=\n").unwrap();
        fs::write(rd_home.join("data.db"), "sqlite").unwrap();
        fs::write(home.join(".ssh/id_rsa"), "key").unwrap();
        fs::write(home.join(".aws/credentials"), "aws").unwrap();

        let policy = LocalPolicy::with_homes(Some(home.clone()), Some(rd_home.clone()));
        assert!(policy.is_sensitive_path(&project.join(".env")));
        assert!(policy.is_sensitive_path(&project.join(".env.local")));
        assert!(!policy.is_sensitive_path(&project.join(".env.example")));
        assert!(policy.is_sensitive_path(&rd_home.join("data.db")));
        assert!(policy.is_sensitive_path(&rd_home.join("tmp/uploads/part.bin")));
        assert!(policy.is_sensitive_path(&rd_home.join("backups/db/data.db.pre-migrate-1")));
        assert!(policy.is_sensitive_path(&home.join(".ssh/id_rsa")));
        assert!(policy.is_sensitive_path(&home.join(".aws/credentials")));
        assert!(policy.is_sensitive_path(Path::new("/etc/shadow")));

        #[cfg(unix)]
        {
            let link = project.join("harmless.txt");
            std::os::unix::fs::symlink(project.join(".env"), &link).unwrap();
            assert!(policy.is_sensitive_path(&link));
        }
    }
}
