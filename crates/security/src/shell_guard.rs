//! The OS guard on the shells bots start (`bash` and background processes), on macOS: a
//! Seatbelt profile built from the command's [`Fence`]. Writes are refused outside the fence's
//! folders, direct network connections outside the machine are refused when the fence sends
//! traffic through the egress proxy, and wherever the fence reaches, the runtime home's private
//! state and the operator's credential stores stay out of reach and the files the server reads
//! as configuration or runs on its own stay read-only. Everything else (processes, IPC, reading
//! the rest of the disk) is allowed, so commands keep their own tools.
//! A command that starts its own Seatbelt sandbox (`swift build`, Chrome, a sandboxed `codex`)
//! cannot do so inside it: macOS refuses a sandbox inside a sandbox.
use std::path::{Path, PathBuf};

use crate::{confinement::sbpl_string, fence::Fence};

/// Runtime-home entries that hold credentials or runtime state. No bot tool reads or writes
/// them; the in-process file tools refuse the same names.
pub const RUNTIME_PRIVATE: [&str; 11] = [
    "credentials.toml",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
    // The managed launcher's update state: staged binaries, receipts, markers and full
    // database copies. Only the operator and the launcher touch it.
    "updates",
    // State bundles: exports, staged imports and the state an import replaced, secrets and
    // database included.
    "state-transfer",
    // The remote port's TLS certificate and private key: a bot holding the key could pose as
    // the server to a desktop that pinned it.
    "tls",
    // Server-only ephemeral scratch (in-flight uploads and channel media caches).
    "tmp",
    // Database migration backups: sensitive copies of `data.db`.
    "backups",
];

/// Runtime-home entries a bot's shell must not reach at all beyond [`RUNTIME_PRIVATE`]: the
/// bots' browser state, which drives the operator's signed-in Chrome.
pub(crate) const SHELL_PRIVATE: [&str; 1] = ["browser"];

/// Runtime-home entries a bot's shell may read but never change: configuration, the tools the
/// server runs outside the guard, and the records it acts on at its next start.
pub(crate) const SHELL_READ_ONLY: [&str; 5] = [
    "config.toml",
    "config.tmp",
    "config.lock",
    "tools",
    "background-processes",
];

/// The agent-browser namespaces of RushDino installs under the operator's home: the sockets of
/// the daemons attached to the operator's Chrome.
const BROWSER_SOCKETS: &str = ".agent-browser/namespaces/rushdino-";

/// The operator's SSH agents (launchd's and 1Password's) and git's credential helpers, which
/// would hand a bot the keys the server's `git_remote` tool keeps for it.
const KEY_AGENTS: &str =
    "(deny network-outbound (regex #\"^/private/tmp/com\\.apple\\.launchd\\.[^/]+/Listeners$\"))\n\
     (deny network-outbound (regex #\"/2BUA8C4S2C\\.com\\.1password/t/agent\\.sock$\"))\n\
     (deny network-outbound (regex #\"/\\.1password/agent\\.sock$\"))\n\
     (deny process-exec (regex #\"/git-credential-[^/]+$\"))\n";

/// Credential stores under the operator's home that a bot's shell may not open: SSH keys, git's
/// and the GitHub CLI's sign-ins (bots push and use `gh` through the server's `git_remote` and
/// `github` tools), cloud and cluster keys, signing keys, and browser profiles with their
/// cookies and saved passwords.
pub const USER_CREDENTIAL_STORES: [&str; 28] = [
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".gemini/oauth_creds.json",
    ".local/share/opencode/auth.json",
    ".ssh",
    ".config/gh",
    ".netrc",
    ".git-credentials",
    ".aws",
    ".kube",
    ".gnupg",
    ".azure",
    ".config/gcloud",
    // Browser profiles on macOS.
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Arc",
    "Library/Application Support/Firefox",
    "Library/Safari",
    "Library/Cookies",
    // Browser profiles on Linux.
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
    ".mozilla",
    ".var/app/com.google.Chrome",
    ".var/app/org.mozilla.firefox",
];

/// Docker's settings file. Every `docker` command reads it, so it is closed only while it holds
/// registry passwords itself instead of leaving them to a credential helper (Docker Desktop's
/// default).
pub const DOCKER_CONFIG: &str = ".docker/config.json";

/// The credential stores under `user_home` a bot's shell may not open: every
/// [`USER_CREDENTIAL_STORES`] entry, and [`DOCKER_CONFIG`] while it holds passwords.
pub fn credential_stores(user_home: &Path) -> Vec<PathBuf> {
    let mut stores: Vec<PathBuf> = USER_CREDENTIAL_STORES
        .iter()
        .map(|store| user_home.join(store))
        .collect();
    let docker = user_home.join(DOCKER_CONFIG);
    if docker_config_holds_passwords(&docker) {
        stores.push(docker);
    }
    stores
}

/// Whether Docker's `config.json` at `path` keeps a registry login itself (`auths` entries with
/// an `auth`, `password` or token), rather than in a credential helper.
pub fn docker_config_holds_passwords(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(config) = serde_json::from_str::<serde_json::Value>(&text) else {
        // A file Docker cannot read either holds nothing it would use; closing it costs nothing.
        return true;
    };
    config
        .get("auths")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|auths| {
            auths.values().any(|entry| {
                ["auth", "password", "identitytoken", "registrytoken"]
                    .iter()
                    .any(|key| {
                        entry
                            .get(key)
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|v| !v.is_empty())
                    })
            })
        })
}

/// Build a normal shell profile with the command fence.
pub fn profile(
    runtime_home: &Path,
    user_home: Option<&Path>,
    fence: &Fence,
) -> Result<String, String> {
    profile_inner(runtime_home, user_home, fence, None)
}

/// Build a Space profile with strict canonical write roots and its network policy.
pub fn profile_for_space(
    runtime_home: &Path,
    user_home: Option<&Path>,
    writable: &[PathBuf],
    proxied_network: bool,
) -> Result<String, String> {
    let fence = Fence {
        writable: Vec::new(),
        proxied_network,
    };
    profile_inner(runtime_home, user_home, &fence, Some(writable))
}

fn profile_inner(
    runtime_home: &Path,
    user_home: Option<&Path>,
    fence: &Fence,
    strict: Option<&[PathBuf]>,
) -> Result<String, String> {
    let home = real(runtime_home)?;
    let user_home = user_home.and_then(|path| real(path).ok());
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if let Some(roots) = strict {
        profile.push_str("(deny file-write*)\n(allow file-write* (literal \"/dev/null\"))\n");
        for root in roots {
            if !root.is_absolute()
                || root.parent().is_none()
                || real(root)? != *root
                || !root.is_dir()
            {
                return Err("Space write roots must be canonical directories".into());
            }
            profile.push_str(&format!(
                "(allow file-write* (subpath {}))\n",
                quoted(root)?
            ));
            // Deny writes to `.git` metadata inside Space roots so a sandboxed command cannot
            // rewrite hooks, config, or `gitdir:` pointers that brokered git/checkpoints read.
            profile.push_str(&format!(
                "(deny file-write* (subpath {}))\n",
                quoted(&root.join(".git"))?
            ));
            profile.push_str(&format!(
                "(deny file-write* (regex #\"^{}/(.+/)?\\.git(/|$)\"))\n",
                regex_escape(&text(root)?)?
            ));
        }
    } else if !fence.writes_anywhere() {
        profile.push_str("(deny file-write*)\n(allow file-write* (subpath \"/dev\"))\n");
        for root in &fence.writable {
            let Some(root) = crate::fence::real(root) else {
                continue;
            };
            profile.push_str(&format!(
                "(allow file-write* (subpath {}))\n",
                quoted(&root)?
            ));
        }
    }
    if fence.proxied_network {
        profile.push_str("(deny network-outbound)\n(allow network-outbound (remote tcp \"localhost:*\"))\n(allow network-outbound (subpath \"/\"))\n");
    }
    for name in RUNTIME_PRIVATE.iter().chain(&SHELL_PRIVATE) {
        profile.push_str(&format!(
            "(deny file-read* file-write* network-outbound (subpath {}))\n",
            quoted(&home.join(name))?
        ));
    }
    // The database by any of its names: the WAL, shared memory, journal and backups.
    profile.push_str(&format!(
        "(deny file-read* file-write* network-outbound (regex #\"^{}/data\\.db\"))\n",
        regex_escape(&text(&home)?)?
    ));
    if let Some(user_home) = &user_home {
        profile.push_str(&format!(
            "(deny file-read* file-write* network-outbound (regex #\"^{}/{}\"))\n",
            regex_escape(&text(user_home)?)?,
            regex_escape(BROWSER_SOCKETS)?
        ));
        for store in credential_stores(user_home) {
            // A store that is a link elsewhere is closed where it leads too.
            let mut paths = vec![store.clone()];
            if let Ok(target) = store.canonicalize() {
                if target != store {
                    paths.push(target);
                }
            }
            for path in paths {
                profile.push_str(&format!(
                    "(deny file-read* file-write* network-outbound (subpath {}))\n",
                    quoted(&path)?
                ));
            }
        }
    }
    profile.push_str(KEY_AGENTS);
    for name in SHELL_READ_ONLY {
        profile.push_str(&format!(
            "(deny file-write* (subpath {}))\n",
            quoted(&home.join(name))?
        ));
    }
    if let Some(user_home) = &user_home {
        for config in crate::fence::cli_config(user_home) {
            profile.push_str(&format!(
                "(deny file-write* (subpath {}))\n",
                quoted(&config)?
            ));
        }
    }
    // The runtime home and every folder above it keep their names, so a command cannot move
    // the protected paths somewhere the rules above do not name.
    for folder in home.ancestors().filter(|folder| folder.parent().is_some()) {
        profile.push_str(&format!(
            "(deny file-write* (literal {}))\n",
            quoted(folder)?
        ));
    }
    Ok(profile)
}

fn real(path: &Path) -> Result<PathBuf, String> {
    let resolved = path
        .canonicalize()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if resolved.parent().is_none() {
        return Err("the runtime home cannot be the root folder".to_owned());
    }
    Ok(resolved)
}

fn text(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))
}

fn quoted(path: &Path) -> Result<String, String> {
    sbpl_string(&text(path)?)
}

/// `text` as a literal inside an SBPL regex; quotes, backslashes and control characters are
/// refused like in [`sbpl_string`].
fn regex_escape(text: &str) -> Result<String, String> {
    sbpl_string(text)?;
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if ".^$|?*+()[]{}".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    Ok(escaped)
}

#[cfg(test)]
#[path = "shell_guard_tests.rs"]
mod tests;

#[cfg(test)]
mod space_git_tests {
    use super::*;

    #[test]
    fn space_profile_denies_writes_to_dot_git_subpaths() {
        let runtime = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().canonicalize().unwrap().join("space");
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::create_dir_all(work.join("nested/.git")).unwrap();

        let profile =
            profile_for_space(runtime.path(), None, std::slice::from_ref(&work), false).unwrap();
        let allow = profile
            .find(&format!(
                "(allow file-write* (subpath \"{}\"))",
                work.display()
            ))
            .unwrap();
        let deny_git = profile
            .find(&format!(
                "(deny file-write* (subpath \"{}\"))",
                work.join(".git").display()
            ))
            .unwrap();
        let escaped = regex_escape(work.to_str().unwrap()).unwrap();
        let deny_nested = profile
            .find(&format!(
                "(deny file-write* (regex #\"^{escaped}/(.+/)?\\.git(/|$)\"))"
            ))
            .unwrap();
        assert!(allow < deny_git && allow < deny_nested, "{profile}");

        #[cfg(target_os = "macos")]
        {
            for script in [
                format!("echo x > {}/new-config", work.join(".git").display()),
                format!("echo x > {}/nested/.git/config", work.display()),
            ] {
                let output = std::process::Command::new(crate::confinement::SANDBOX_EXEC)
                    .arg("-p")
                    .arg(&profile)
                    .args(["/bin/sh", "-c", &script])
                    .output()
                    .unwrap();
                assert!(!output.status.success(), "`{script}` must be denied");
            }
            for script in [
                format!("echo ok > {}/notes.md", work.display()),
                format!("echo ok > {}/.gitignore", work.display()),
            ] {
                let output = std::process::Command::new(crate::confinement::SANDBOX_EXEC)
                    .arg("-p")
                    .arg(&profile)
                    .args(["/bin/sh", "-c", &script])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "`{script}` must be allowed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
}
