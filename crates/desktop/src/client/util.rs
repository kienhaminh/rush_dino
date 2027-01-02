//! Shared atomic file persistence and SHA-256 helpers for `client` and `runtime`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Context as _;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Creates `path` and any missing parents with owner-only (`0o700`) permissions on Unix.
pub(crate) fn create_private_dir_all(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Flushes directory metadata to disk on Unix; no-op on other platforms.
pub(crate) fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn write_atomic_impl(path: &Path, bytes: &[u8], durable: bool) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("file");
    let tmp = path.with_file_name(format!(".{stem}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        if durable {
            file.sync_all()?;
        } else {
            file.flush()?;
        }
        drop(file);
        fs::rename(&tmp, path)?;
        if durable
            && let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            sync_dir(parent)?;
        }
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

/// Atomically writes `bytes` to `path` via a unique `0o600` sibling temp file and rename.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_impl(path, bytes, false)
}

/// Like [`write_atomic`], additionally fsyncing both the temporary file and parent directory.
pub(crate) fn write_atomic_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_impl(path, bytes, true)
}

/// Atomically serializes `value` as compact JSON and writes it to `path`.
pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    write_atomic(path, &bytes).with_context(|| format!("failed to replace {}", path.display()))
}

/// Atomically serializes `value` as pretty JSON and writes it to `path`.
pub(crate) fn write_json_pretty_atomic<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    write_atomic(path, &bytes).with_context(|| format!("failed to replace {}", path.display()))
}

/// Durably and atomically serializes `value` as compact JSON and writes it to `path`.
pub(crate) fn write_json_durable<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    write_atomic_durable(path, &bytes)
        .with_context(|| format!("failed to replace {}", path.display()))
}

/// Durably and atomically serializes `value` as pretty JSON and writes it to `path`.
pub(crate) fn write_json_pretty_durable<T: Serialize>(
    path: &Path,
    value: &T,
) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    write_atomic_durable(path, &bytes)
        .with_context(|| format!("failed to replace {}", path.display()))
}

/// Lowercase hexadecimal SHA-256 digest of `bytes`.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_atomic_and_json_round_trip_with_private_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("state.json");

        write_json_pretty_durable(&path, &json!({ "ok": true })).expect("write json");
        let raw = fs::read_to_string(&path).expect("read back");
        assert!(raw.contains("\"ok\": true"));

        write_atomic(&path, b"updated").expect("overwrite atomically");
        assert_eq!(fs::read_to_string(&path).expect("read"), "updated");

        let entries: Vec<_> = fs::read_dir(path.parent().unwrap())
            .expect("read_dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1, "no leftover temp files");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
