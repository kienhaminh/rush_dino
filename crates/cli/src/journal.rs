//! Private caller-local canonical requests, durable before the first send.
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

pub enum Recorded {
    New,
    Retry,
}

fn failure(error: impl std::fmt::Display) -> AppError {
    AppError::Agent(format!(
        "cannot journal the request; nothing was sent: {error}"
    ))
}

fn payload_digest(payload: &Value) -> String {
    let encoded = serde_json::to_string(payload).unwrap_or_default();
    rushdino_common::digest::sha256_hex(encoded)
}

/// Persists the entry atomically; an existing entry must match exactly.
pub fn record(root: &Path, request_id: &str, payload: &Value, route: &str) -> Result<Recorded> {
    if request_id.trim().is_empty() {
        return Err(AppError::Validation("requestId must not be blank".into()));
    }
    let tmp_root = root.join("tmp");
    let dir = tmp_root.join("command-journal");
    fs::create_dir_all(&dir).map_err(failure)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_root, fs::Permissions::from_mode(0o700));
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let name = rushdino_common::digest::sha256_hex(request_id);
    let path = dir.join(format!("{name}.json"));
    let digest = payload_digest(payload);
    let entry = json!({
        "requestId": request_id,
        "payloadDigest": digest,
        "payload": payload,
        "route": route,
        "createdAt": chrono::Utc::now().to_rfc3339(),
    });
    let temp = dir.join(format!("{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = write_synced(&temp, &entry);
    let linked = written.and_then(|()| publish_new(&temp, &path));
    let _ = fs::remove_file(&temp);
    match linked {
        Ok(()) => {
            #[cfg(unix)]
            File::open(&dir)
                .and_then(|d| d.sync_all())
                .map_err(failure)?;
            Ok(Recorded::New)
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let existing: Value =
                serde_json::from_slice(&fs::read(&path).map_err(failure)?).map_err(failure)?;
            let same = existing["payloadDigest"] == entry["payloadDigest"]
                && existing["route"] == entry["route"];
            if same {
                Ok(Recorded::Retry)
            } else {
                Err(AppError::Conflict(format!(
                    "requestId {request_id:?} is already journaled with a different payload or route ({})",
                    path_label(&path)
                )))
            }
        }
        Err(error) => Err(failure(error)),
    }
}

#[cfg(unix)]
fn publish_new(temp: &Path, path: &Path) -> std::io::Result<()> {
    fs::hard_link(temp, path)
}

#[cfg(windows)]
fn publish_new(temp: &Path, path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};

    let temp: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // No REPLACE_EXISTING: a racing writer must never overwrite the first entry.
    if unsafe { MoveFileExW(temp.as_ptr(), path.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn write_synced(path: &PathBuf, entry: &Value) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(entry.to_string().as_bytes())?;
    file.sync_all()
}

fn path_label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
