use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::Result;
use crate::templates;

/// Returns the RushDino data directory. Default is always `~/.rushdino`.
/// Use `RUSHDINO_HOME` to override.
pub fn canonical_home_dir() -> PathBuf {
    if let Ok(home) = std::env::var("RUSHDINO_HOME") {
        return PathBuf::from(home);
    }
    dirs::home_dir()
        .or_else(|| std::env::var("HOME").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".rushdino")
}

pub fn default_home_dir() -> PathBuf {
    canonical_home_dir()
}

/// The folder in the runtime home where a bot without a Space or folder of its own starts:
/// its shell's working folder and the base of its relative file paths. It keeps bot files away
/// from the configuration and the database, and it is where the Linux shell guard lets a
/// command add files (it cannot below a folder that holds private files).
pub const WORK_DIR: &str = "work";

/// `home`'s [`WORK_DIR`], created when missing.
pub fn work_dir(home: &Path) -> PathBuf {
    let work = home.join(WORK_DIR);
    if let Err(error) = fs::create_dir_all(&work) {
        tracing::warn!(path = %work.display(), "cannot create the bots' work folder: {error}");
    }
    work
}

/// Prepares the home directory the app and the CLI use.
pub fn ensure_rushdino_dir() -> Result<PathBuf> {
    let home = canonical_home_dir();
    ensure_rushdino_dir_at(&home)?;
    Ok(home)
}

/// Prepares a home without installing teammates; Main is built in (ADR 0102).
pub fn ensure_rushdino_dir_at(home: &Path) -> Result<()> {
    fs::create_dir_all(home)?;
    #[cfg(windows)]
    crate::windows_permissions::secure_directory(home)?;
    #[cfg(unix)]
    secure_directory_if_unix(home)?;
    for dir in ["documents", "logs", "skills", "agents", WORK_DIR] {
        fs::create_dir_all(home.join(dir))?;
    }
    // Folders of removed features (ADR 0102) or retired runtime layouts; nothing reads them any more.
    for retired in [
        "trials",
        "studios",
        "projects",
        "plugins",
        "workspaces",
        ".supervisor",
        "upload-staging",
    ] {
        remove_retired_dir(&home.join(retired))?;
    }
    remove_retired_dir(&home.join("tmp/telegram-media"))?;
    for dead_file in [
        ".workflow-dispatcher.lock",
        "data.db.workflow-dispatcher.lock",
        ".rushdino-state.json",
        ".shared-agent-definitions-v1",
    ] {
        remove_retired_file(&home.join(dead_file))?;
    }

    #[cfg(not(any(test, feature = "test-support")))]
    crate::asset_sync::ensure_bundled_core_skills(home)?;
    #[cfg(any(test, feature = "test-support"))]
    crate::asset_sync::sync_skills_from_dir(
        home,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../catalog/skills"),
    )?;

    write_if_missing(
        &home.join("config.toml"),
        default_config_template(home).as_bytes(),
    )?;
    let credentials_path = home.join("credentials.toml");
    #[cfg(unix)]
    {
        write_if_missing(&credentials_path, default_credentials_template().as_bytes())?;
        secure_if_unix(&credentials_path)?;
    }
    #[cfg(windows)]
    write_private_credentials_if_missing(&credentials_path)?;

    Ok(())
}

#[cfg(windows)]
fn write_private_credentials_if_missing(path: &Path) -> Result<()> {
    use std::io::Write;

    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    crate::windows_permissions::credential_file_options(&mut options);
    match options.open(path) {
        Ok(mut file) => {
            crate::windows_permissions::secure_file(&file)?;
            file.write_all(default_credentials_template().as_bytes())?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            crate::windows_permissions::secure_existing_file(path)?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn write_if_missing(path: &Path, content: &[u8]) -> Result<()> {
    if !path.exists() {
        fs::write(path, content)?;
    }
    Ok(())
}

fn default_config_template(home: &Path) -> String {
    templates::CONFIG_TOML
        .replace(
            "\"{home_path}\"",
            &toml::Value::String(home.display().to_string()).to_string(),
        )
        .replace(
            "\"{db_path}\"",
            &toml::Value::String(home.join("data.db").display().to_string()).to_string(),
        )
}

fn default_credentials_template() -> &'static str {
    templates::CREDENTIALS_TOML
}

/// Only the owner may enter the runtime home, whatever the umask: it holds the database, logs
/// and configuration, and a server install may sit outside a private home folder.
#[cfg(unix)]
fn secure_directory_if_unix(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    if mode & 0o077 == 0 {
        return Ok(());
    }
    match fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o700)) {
        // Someone else's folder (a shared mount): leave it as its owner set it.
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            tracing::warn!(path = %path.display(), "cannot make the runtime home private: {error}");
            Ok(())
        }
        result => Ok(result?),
    }
}

fn remove_retired_dir(path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn remove_retired_file(path: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(());
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn secure_if_unix(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(test)]
#[path = "init_tests.rs"]
mod tests;
