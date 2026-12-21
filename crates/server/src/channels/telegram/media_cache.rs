//! Ephemeral, conversation-scoped local cache for inbound Telegram media attachments.
//! Keeps transient Telegram photos/files out of durable Context Hub storage (`context_hub_sources`).

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(crate) const TG_MEDIA_PREFIX: &str = "rushdino://tg-media/";
pub(crate) const MEDIA_CACHE_DIR: &str = "tmp/telegram/media";
const MAX_AGE_SECS: u64 = 24 * 60 * 60;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_META_BYTES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaMeta {
    pub conversation_id: String,
    pub filename: String,
    pub created_at: u64,
}

fn cache_dir(home_dir: &Path) -> PathBuf {
    home_dir.join(MEDIA_CACHE_DIR)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ensure_cache_dir(home_dir: &Path) -> std::io::Result<PathBuf> {
    let tmp_root = home_dir.join("tmp");
    let telegram_root = tmp_root.join("telegram");
    let dir = cache_dir(home_dir);
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&tmp_root, &telegram_root, &dir] {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
    Ok(dir)
}

fn write_private_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)
}

fn open_nofollow(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
}

fn remove_entry(dir: &Path, id: &str) -> bool {
    let bin = fs::remove_file(dir.join(format!("{id}.bin"))).is_ok();
    let json = fs::remove_file(dir.join(format!("{id}.json"))).is_ok();
    bin || json
}

pub(crate) fn prune_home(home_dir: &Path) -> usize {
    prune(&cache_dir(home_dir), now_secs())
}

fn prune(dir: &Path, now: u64) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut live: Vec<(String, u64, u64)> = Vec::new();
    let mut total_bytes = 0u64;
    let mut removed = 0usize;

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(id) = name.strip_suffix(".json") {
            if !valid_id(id) || dir.join(format!("{id}.bin")).exists() {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let created_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(now);
            if now.saturating_sub(created_at) > MAX_AGE_SECS && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
            continue;
        }
        let Some(id) = name.strip_suffix(".bin") else {
            continue;
        };
        if !valid_id(id) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let size = meta.len();
        let created_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(now);

        if now.saturating_sub(created_at) > MAX_AGE_SECS {
            if remove_entry(dir, id) {
                removed += 1;
            }
            continue;
        }
        total_bytes = total_bytes.saturating_add(size);
        live.push((id.to_owned(), created_at, size));
    }

    if total_bytes <= MAX_TOTAL_BYTES {
        return removed;
    }
    live.sort_by_key(|(_, created_at, _)| *created_at);
    for (id, _, size) in live {
        if total_bytes <= MAX_TOTAL_BYTES {
            break;
        }
        if remove_entry(dir, &id) {
            removed += 1;
        }
        total_bytes = total_bytes.saturating_sub(size);
    }
    removed
}

/// Stores transient Telegram attachment bytes outside `work/` and outside Context Hub.
pub(crate) fn store(
    home_dir: &Path,
    conversation_id: &str,
    filename: &str,
    bytes: &[u8],
) -> std::io::Result<String> {
    let dir = ensure_cache_dir(home_dir)?;
    let now = now_secs();
    let id = Uuid::new_v4().simple().to_string();
    let meta = MediaMeta {
        conversation_id: conversation_id.to_owned(),
        filename: filename.to_owned(),
        created_at: now,
    };
    let meta_bytes = serde_json::to_vec(&meta)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let bin_path = dir.join(format!("{id}.bin"));
    let meta_path = dir.join(format!("{id}.json"));
    if let Err(err) = write_private_new(&bin_path, bytes) {
        let _ = fs::remove_file(&bin_path);
        return Err(err);
    }
    if let Err(err) = write_private_new(&meta_path, &meta_bytes) {
        remove_entry(&dir, &id);
        return Err(err);
    }
    prune(&dir, now);
    Ok(id)
}

pub(crate) fn read_meta(home_dir: &Path, id: &str) -> Option<MediaMeta> {
    if !valid_id(id) {
        return None;
    }
    let path = cache_dir(home_dir).join(format!("{id}.json"));
    let file = open_nofollow(&path).ok()?;
    let mut buf = Vec::new();
    file.take((MAX_META_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_META_BYTES {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

pub(crate) fn read_bytes_bounded(home_dir: &Path, id: &str, max_bytes: usize) -> Option<Vec<u8>> {
    if !valid_id(id) {
        return None;
    }
    let path = cache_dir(home_dir).join(format!("{id}.bin"));
    let file = open_nofollow(&path).ok()?;
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_reads_and_validates_ephemeral_media_entries() {
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), "telegram-dm:main:1:777", "photo.png", b"pixels").unwrap();
        assert!(valid_id(&id));

        assert!(dir
            .path()
            .join("tmp/telegram/media")
            .join(format!("{id}.bin"))
            .is_file());
        assert!(dir
            .path()
            .join("tmp/telegram/media")
            .join(format!("{id}.json"))
            .is_file());

        let meta = read_meta(dir.path(), &id).unwrap();
        assert_eq!(meta.conversation_id, "telegram-dm:main:1:777");
        assert_eq!(meta.filename, "photo.png");

        assert_eq!(
            read_bytes_bounded(dir.path(), &id, 16).as_deref(),
            Some(&b"pixels"[..])
        );
        assert!(read_bytes_bounded(dir.path(), &id, 3).is_none());

        // Reject malformed or path-traversal IDs.
        assert!(read_meta(dir.path(), "../escape").is_none());
        assert!(read_bytes_bounded(dir.path(), &"a".repeat(31), 16).is_none());
        assert!(read_bytes_bounded(dir.path(), &"A".repeat(32), 16).is_none());
        assert!(read_bytes_bounded(dir.path(), &"a".repeat(33), 16).is_none());
    }

    #[test]
    fn prunes_entries_older_than_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let id = store(dir.path(), "conv", "old.png", b"old").unwrap();
        let future = now_secs() + MAX_AGE_SECS + 5;
        assert_eq!(prune(&cache_dir(dir.path()), future), 1);
        assert!(read_meta(dir.path(), &id).is_none());
        assert!(read_bytes_bounded(dir.path(), &id, 16).is_none());
    }

    #[test]
    fn prunes_orphaned_meta_files_older_than_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ensure_cache_dir(dir.path()).unwrap();
        let id = "a".repeat(32);
        let meta_path = cache.join(format!("{id}.json"));
        fs::write(&meta_path, b"{}").unwrap();
        let future = now_secs() + MAX_AGE_SECS + 5;
        assert_eq!(prune(&cache, future), 1);
        assert!(!meta_path.exists());
    }
}
