//! The OS guard on the shells bots start (`bash` and background processes): a Seatbelt profile
//! that allows everything except reaching the runtime home's private state. It is not a
//! sandbox: commands keep the whole machine, the network and their own tools; only the
//! secrets, the database, update state and the bots' browser sessions are out of reach, and the
//! files the server reads as configuration or runs on its own stay read-only.
//! A command that starts its own Seatbelt sandbox (`swift build`, Chrome, a sandboxed `codex`)
//! cannot do so inside it: macOS refuses a sandbox inside a sandbox.
use std::path::{Path, PathBuf};

use crate::confinement::sbpl_string;

/// Runtime-home entries that hold credentials or runtime state. No bot tool reads or writes
/// them; the in-process file tools refuse the same names.
pub const RUNTIME_PRIVATE: [&str; 8] = [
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

/// The Seatbelt profile for a bot's shell under `runtime_home`. `user_home` is the operator's
/// home folder, where agent-browser keeps its daemon sockets. Both are resolved through
/// symlinks first, since Seatbelt matches real paths.
pub fn profile(runtime_home: &Path, user_home: Option<&Path>) -> Result<String, String> {
    let home = real(runtime_home)?;
    let mut profile = String::from("(version 1)\n(allow default)\n");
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
    if let Some(user_home) = user_home.and_then(|path| real(path).ok()) {
        profile.push_str(&format!(
            "(deny file-read* file-write* network-outbound (regex #\"^{}/{}\"))\n",
            regex_escape(&text(&user_home)?)?,
            regex_escape(BROWSER_SOCKETS)?
        ));
    }
    for name in SHELL_READ_ONLY {
        profile.push_str(&format!(
            "(deny file-write* (subpath {}))\n",
            quoted(&home.join(name))?
        ));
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
