use std::path::{Path, PathBuf};

use rushdino_common::{AppError, Result};

/// The same names the OS guard on bot shells hides (`rushdino_security::shell_guard`).
const PROTECTED_READ_STATE: &[&str] = &rushdino_security::shell_guard::RUNTIME_PRIVATE;

/// Files holding private credentials: `read` refuses them, so `edit` and
/// `write` need no prior read and never echo their content. An env template a
/// repository commits for others to copy (`.env.example`) holds no secret.
pub fn is_credentials_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "credentials.toml"
        || name == ".env"
        || name
            .strip_prefix(".env.")
            .is_some_and(|suffix| !is_env_template_suffix(suffix))
}

/// The ends of env template names, as in `.env.example`, `.env.sample` and `.env.template`.
const ENV_TEMPLATE_SUFFIXES: [&str; 3] = ["example", "sample", "template"];

/// Whether `suffix`, what follows `.env.` in a name, makes it an env template.
pub fn is_env_template_suffix(suffix: &str) -> bool {
    ENV_TEMPLATE_SUFFIXES.contains(&suffix)
}

/// Resolves `path` through symlinks using its nearest existing ancestor when the leaf does not exist yet.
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

/// Whether `path` points at protected runtime secrets, SQLite state, or lockfiles under `runtime_home`.
pub fn is_protected_runtime_read(path: &Path, runtime_home: &Path) -> bool {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    let candidate = resolve_with_existing_ancestor(path);
    PROTECTED_READ_STATE.iter().any(|name| {
        let protected = home.join(name);
        let protected_canon = resolve_with_existing_ancestor(&protected);
        candidate == protected_canon
            || candidate.starts_with(&protected_canon)
            || path == home.join(name)
            || path.starts_with(home.join(name))
            || same_file(path, &protected_canon)
    })
}

/// Whether in-process file tools (`read`, `grep`, `glob`) must deny access to `path`.
/// Canonicalizes `path` when possible so symlinks cannot disguise credential or runtime files.
pub fn is_read_denied(path: &Path, runtime_home: &Path) -> bool {
    if is_credentials_file(path) || is_protected_runtime_read(path, runtime_home) {
        return true;
    }
    if let Ok(canonical) = path.canonicalize() {
        return is_credentials_file(&canonical)
            || is_protected_runtime_read(&canonical, runtime_home);
    }
    false
}

/// Runtime configuration and update state are operator-owned, even when a workspace contains them.
pub(crate) fn protect_runtime_config(path: &Path, runtime_home: &Path) -> Result<()> {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    if is_operator_state(path, &home, "updates") {
        return Err(AppError::Validation(
            "the managed launcher's update state is operator-owned".to_owned(),
        ));
    }
    if is_operator_state(path, &home, "state-transfer") {
        return Err(AppError::Validation(
            "state bundles and backups are operator-owned".to_owned(),
        ));
    }
    if is_operator_state(path, &home, "tmp") {
        return Err(AppError::Validation(
            "server temporary storage is operator-owned".to_owned(),
        ));
    }
    if is_operator_state(path, &home, "backups") {
        return Err(AppError::Validation(
            "database backups are operator-owned".to_owned(),
        ));
    }
    for name in [
        "config.toml",
        "config.tmp",
        "config.lock",
        "credentials.toml",
    ] {
        let protected = home.join(name);
        if path == protected
            || protected
                .canonicalize()
                .is_ok_and(|resolved| path == resolved)
            || same_file(path, &protected)
        {
            return Err(AppError::Validation(
                "runtime configuration is operator-owned".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Checks whether an unrestricted absolute write outside the workspace is permitted.
/// Blocks protected runtime state, `.env*` / `credentials.toml`, operator credential
/// stores under `$HOME`, and system password/sudoers files (including via symlinks).
pub(crate) fn check_unrestricted_write_allowed(path: &Path, runtime_home: &Path) -> Result<()> {
    protect_runtime_config(path, runtime_home)?;
    if is_read_denied(path, runtime_home) {
        return Err(AppError::Validation(
            "Access denied: this file contains private credentials or protected runtime state."
                .to_owned(),
        ));
    }
    let resolved = resolve_with_existing_ancestor(path);
    for candidate in [path, resolved.as_path()] {
        for sys_path in ["/etc/shadow", "/etc/master.passwd", "/etc/sudoers"] {
            let sys = Path::new(sys_path);
            if candidate == sys || candidate.starts_with(sys) {
                return Err(AppError::Validation(
                    "Access denied: system security files cannot be modified.".to_owned(),
                ));
            }
        }
    }
    if let Some(user_home) = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        let user_home_canon = resolve_with_existing_ancestor(&user_home);
        for entry in rushdino_security::shell_guard::USER_CREDENTIAL_STORES {
            let p1 = user_home.join(entry);
            let p2 = user_home_canon.join(entry);
            for candidate in [path, resolved.as_path()] {
                if candidate == p1
                    || candidate.starts_with(&p1)
                    || candidate == p2
                    || candidate.starts_with(&p2)
                {
                    return Err(AppError::Validation(
                        "Access denied: operator credential stores cannot be modified.".to_owned(),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Whether `path` is inside the runtime home's folder `name` (`updates/`, `state-transfer/`,
/// `tmp/`, `backups/`), by any spelling.
fn is_operator_state(path: &Path, home: &Path, name: &str) -> bool {
    let folder = home.join(name);
    if path.starts_with(&folder) {
        return true;
    }
    let resolved = resolve_with_existing_ancestor(path);
    let folder = resolve_with_existing_ancestor(&folder);
    resolved.starts_with(folder)
}

#[cfg(unix)]
fn same_file(first: &Path, second: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(first), std::fs::metadata(second)) {
        (Ok(first), Ok(second)) => first.dev() == second.dev() && first.ino() == second.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_first: &Path, _second: &Path) -> bool {
    false
}
