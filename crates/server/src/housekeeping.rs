//! Periodic housekeeping for ephemeral files, expired backups, stale caches, orphaned atomic
//! temps, OS junk, retired legacy leftovers, rotated logs, and old browser screenshots under the
//! runtime home (`~/.rushdino/`).
//!
//! Active databases, active lockfiles, configuration, credentials, TLS keys, and durable user
//! assets (`work/uploads/`, `documents/images/`, `documents/videos/`, `space-files/`, `agents/`,
//! `skills/`, and root markdown files) are never removed automatically.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::{state_transfer::TransferJobs, uploads::UploadRegistry};

pub(crate) const EVERY: Duration = Duration::from_secs(60 * 60);
const MAX_LOG_BYTES: u64 = 20 * 1024 * 1024;
const TEMP_TTL: Duration = Duration::from_secs(60 * 60);
const SCRATCH_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const INCOMPLETE_BACKUP_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const JOURNAL_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const DB_BACKUP_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const UPDATE_BACKUP_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const SCREENSHOT_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const STATE_BACKUP_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const CATALOG_CACHE_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const IMPORTED_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const DB_MIGRATION_BACKUPS_KEPT: usize = 3;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HousekeepingReport {
    pub uploads_removed: usize,
    pub telegram_media_removed: usize,
    pub legacy_removed: usize,
    pub db_backups_removed: usize,
    pub update_backups_removed: usize,
    pub update_temps_removed: usize,
    pub transfer_exports_removed: usize,
    pub transfer_scratch_removed: usize,
    pub transfer_backups_removed: usize,
    pub journal_entries_removed: usize,
    pub catalog_caches_removed: usize,
    pub temp_files_removed: usize,
    pub screenshots_removed: usize,
    pub log_rotated: bool,
}

impl HousekeepingReport {
    pub(crate) fn total_cleaned(&self) -> usize {
        self.uploads_removed
            + self.telegram_media_removed
            + self.legacy_removed
            + self.db_backups_removed
            + self.update_backups_removed
            + self.update_temps_removed
            + self.transfer_exports_removed
            + self.transfer_scratch_removed
            + self.transfer_backups_removed
            + self.journal_entries_removed
            + self.catalog_caches_removed
            + self.temp_files_removed
            + self.screenshots_removed
    }
}

pub(crate) async fn run_once(
    home: &Path,
    db_path: &Path,
    uploads: &UploadRegistry,
    transfers: &TransferJobs,
) -> HousekeepingReport {
    run_once_with_now(
        home,
        db_path,
        uploads,
        transfers,
        SystemTime::now(),
        MAX_LOG_BYTES,
    )
    .await
}

async fn run_once_with_now(
    home: &Path,
    db_path: &Path,
    uploads: &UploadRegistry,
    transfers: &TransferJobs,
    now: SystemTime,
    max_log_bytes: u64,
) -> HousekeepingReport {
    let uploads_removed = uploads.sweep_home_at(home, now).await;
    let home = home.to_path_buf();
    let db_path = db_path.to_path_buf();
    let export_running = transfers.has_running_kind("export");
    let import_running = transfers.has_running_kind("import");
    let transfer_exports_removed = transfers.sweep_stale_exports(&home);

    let mut report = tokio::task::spawn_blocking(move || {
        let (legacy_dirs, legacy_service) = remove_legacy_dirs(&home, now);
        let migrated_skipped = usize::from(migrate_legacy_skipped_versions(&home));
        let (root_legacy, temp_files_removed) = sweep_root_temps_and_junk(&home, now);
        let imported_removed = sweep_old_imported_memory_files(&home, now);
        HousekeepingReport {
            uploads_removed: 0,
            telegram_media_removed: crate::telegram::media_cache::prune_home(&home),
            legacy_removed: legacy_dirs
                + legacy_service
                + migrated_skipped
                + root_legacy
                + imported_removed,
            db_backups_removed: sweep_db_backups(&home, &db_path, now),
            update_backups_removed: sweep_update_backups(&home, now),
            update_temps_removed: sweep_update_temps(&home, now),
            transfer_exports_removed: 0,
            transfer_scratch_removed: sweep_transfer_scratch(
                &home,
                now,
                export_running,
                import_running,
            ),
            transfer_backups_removed: sweep_transfer_backups(&home, now, import_running),
            journal_entries_removed: sweep_command_journal(&home, now),
            catalog_caches_removed: sweep_model_catalogs(&home, now),
            temp_files_removed,
            screenshots_removed: sweep_screenshots(&home, now),
            log_rotated: rotate_server_log(&home, max_log_bytes),
        }
    })
    .await
    .unwrap_or_default();

    report.uploads_removed = uploads_removed;
    report.transfer_exports_removed = transfer_exports_removed;

    if report.total_cleaned() > 0 || report.log_rotated {
        tracing::info!(
            uploads_removed = report.uploads_removed,
            telegram_media_removed = report.telegram_media_removed,
            legacy_removed = report.legacy_removed,
            db_backups_removed = report.db_backups_removed,
            update_backups_removed = report.update_backups_removed,
            update_temps_removed = report.update_temps_removed,
            transfer_exports_removed = report.transfer_exports_removed,
            transfer_scratch_removed = report.transfer_scratch_removed,
            transfer_backups_removed = report.transfer_backups_removed,
            journal_entries_removed = report.journal_entries_removed,
            catalog_caches_removed = report.catalog_caches_removed,
            temp_files_removed = report.temp_files_removed,
            screenshots_removed = report.screenshots_removed,
            log_rotated = report.log_rotated,
            "runtime housekeeping completed"
        );
    }
    report
}

fn is_older_than(meta: &fs::Metadata, now: SystemTime, ttl: Duration) -> bool {
    meta.modified()
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age > ttl)
}

fn remove_regular_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    fs::remove_file(path).is_ok()
}

fn remove_regular_dir(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    fs::remove_dir_all(path).is_ok()
}

fn remove_legacy_dirs(home: &Path, now: SystemTime) -> (usize, usize) {
    let mut removed = 0usize;
    for rel in ["upload-staging", "tmp/telegram-media"] {
        if remove_regular_dir(&home.join(rel)) {
            removed += 1;
        }
    }
    let service_removed =
        sweep_prefixed_dirs(&home.join("service"), "before-release-", now, DB_BACKUP_TTL);
    (removed, service_removed)
}

/// Moves legacy root `skipped_versions.json` into `updates/skipped-versions.json`.
fn migrate_legacy_skipped_versions(home: &Path) -> bool {
    let legacy = home.join("skipped_versions.json");
    let Ok(meta) = fs::symlink_metadata(&legacy) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let target = rushdino_common::updates::skipped_versions_path(home);
    if target.exists() {
        return fs::remove_file(&legacy).is_ok();
    }
    let Ok(bytes) = fs::read(&legacy) else {
        return false;
    };
    if rushdino_common::updates::directory(home).is_err() {
        return false;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut opts) = options.open(&target) else {
        return false;
    };
    use std::io::Write as _;
    if opts.write_all(&bytes).is_err() || opts.sync_all().is_err() {
        let _ = fs::remove_file(&target);
        return false;
    }
    drop(opts);
    fs::remove_file(&legacy).is_ok()
}

fn is_legacy_root_db_backup(name: &str, active_db_name: &str) -> bool {
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .unwrap_or(name);
    if base == active_db_name || base == "data.db" {
        return false;
    }
    let db_prefix = |suffix: &str| {
        base.strip_prefix(active_db_name)
            .or_else(|| base.strip_prefix("data.db"))
            .is_some_and(|rest| rest.starts_with(suffix))
    };
    db_prefix(".pre-migrate-")
        || db_prefix(".pre-baseline-")
        || db_prefix(".pre-release-")
        || db_prefix(".release-")
        || db_prefix(".migration-archive-")
        || (base.starts_with("data-before-folder-spaces-") && base.ends_with(".db"))
}

/// Expires abandoned `waiting_for_device` / `running` jobs whose deadline has passed,
/// then deletes terminal (`expired`, `completed`, `cancelled`, `invalidated`) `space_local_jobs`
/// rows older than 7 days using a sargable `created_at` comparison.
pub(crate) async fn prune_stale_local_jobs(
    pool: &sqlx::SqlitePool,
) -> rushdino_common::Result<u64> {
    let expired: Vec<String> = sqlx::query_scalar(
        "UPDATE space_local_jobs \
         SET state = 'expired', lease_id = NULL \
         WHERE state IN ('waiting_for_device', 'running') \
           AND expires_at <= datetime('now') \
         RETURNING id",
    )
    .fetch_all(pool)
    .await?;
    crate::spaces::local_jobs::forget_many(&expired);
    if !expired.is_empty() {
        crate::spaces::local_jobs::notify_change();
    }

    let result = sqlx::query(
        "DELETE FROM space_local_jobs \
         WHERE state IN ('expired', 'completed', 'cancelled', 'invalidated') \
           AND created_at <= datetime('now', '-7 days')",
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

fn sweep_db_backups(home: &Path, db_path: &Path, now: SystemTime) -> usize {
    let mut removed = 0usize;
    let active_db_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data.db");

    // 1. Collect candidate directories (home and db_path parent if distinct).
    let mut roots = vec![home.to_path_buf()];
    if let Some(parent) = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty() && *p != home)
    {
        roots.push(parent.to_path_buf());
    }

    // 2. Clean `backups/db/`: remove entries older than TTL, then cap remaining migration copies.
    let mut live_migration_copies: Vec<(u64, PathBuf)> = Vec::new();
    let migration_prefix = format!("{active_db_name}.pre-migrate-");
    for root in &roots {
        let backups_dir = root.join("backups/db");
        let Ok(entries) = fs::read_dir(&backups_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            if is_older_than(&meta, now, DB_BACKUP_TTL) {
                if fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(stamp) = name
                .strip_prefix(&migration_prefix)
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<u64>().ok())
            {
                live_migration_copies.push((stamp, path));
            }
        }
    }
    live_migration_copies.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let excess = live_migration_copies
        .len()
        .saturating_sub(DB_MIGRATION_BACKUPS_KEPT);
    for (_, old) in &live_migration_copies[..excess] {
        if remove_regular_file(old) {
            removed += 1;
        }
        for sidecar in ["-wal", "-shm"] {
            let mut side = old.as_os_str().to_os_string();
            side.push(sidecar);
            if remove_regular_file(&PathBuf::from(side)) {
                removed += 1;
            }
        }
    }

    // 3. Clean legacy/obsolete DB backups scattered at root older than TTL.
    for root in &roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !is_legacy_root_db_backup(name, active_db_name) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            if is_older_than(&meta, now, DB_BACKUP_TTL) && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }

    removed
}

fn sweep_update_backups(home: &Path, now: SystemTime) -> usize {
    let updates_dir = home.join("updates");
    let Ok(entries) = fs::read_dir(&updates_dir) else {
        return 0;
    };
    let busy =
        updates_dir.join("installing.json").exists() || updates_dir.join("failure.json").exists();
    let keep_pending_bin = rushdino_common::updates::staged_update(home).map(|s| s.path);
    let mut removed = 0usize;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let is_rollback = matches!(
            name,
            "rollback.db" | "rollback.db-wal" | "rollback.db-shm" | "rushdino-previous"
        );
        if is_rollback {
            if !busy
                && is_older_than(&meta, now, UPDATE_BACKUP_TTL)
                && fs::remove_file(&path).is_ok()
            {
                removed += 1;
            }
            continue;
        }
        let is_orphaned_release_bin = name.starts_with("rushdino-")
            && name != "rushdino-previous"
            && keep_pending_bin.as_deref() != Some(path.as_path());
        if is_orphaned_release_bin
            && is_older_than(&meta, now, TEMP_TTL)
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

fn sweep_update_temps(home: &Path, now: SystemTime) -> usize {
    let updates_dir = home.join("updates");
    let Ok(entries) = fs::read_dir(&updates_dir) else {
        return 0;
    };
    let installing = updates_dir.join("installing.json").exists();
    let mut removed = 0usize;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let is_download_temp = (name.starts_with(".download-") && name.ends_with(".tmp"))
            || name.starts_with(".staging-")
            || name.ends_with(".tmp");
        let is_preflight_db = !installing
            && matches!(
                name,
                "preflight.db" | "preflight.db-wal" | "preflight.db-shm"
            );
        if !is_download_temp && !is_preflight_db {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if is_older_than(&meta, now, TEMP_TTL) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn sweep_transfer_scratch(
    home: &Path,
    now: SystemTime,
    export_running: bool,
    import_running: bool,
) -> usize {
    let transfer_root = home.join(crate::state_transfer::DIR);
    let mut removed = 0usize;

    if !export_running {
        removed += sweep_prefixed_dirs(&transfer_root, "export-", now, SCRATCH_TTL);
    }

    if !import_running {
        removed += sweep_prefixed_dirs(
            &transfer_root.join("pending"),
            "incoming-",
            now,
            SCRATCH_TTL,
        );
        let legacy = transfer_root.join("staging");
        if let Ok(meta) = fs::symlink_metadata(&legacy) {
            if meta.is_dir()
                && !meta.file_type().is_symlink()
                && !legacy.join("ready/pending.json").is_file()
                && !legacy.join("undo.json").is_file()
                && fs::remove_dir_all(&legacy).is_ok()
            {
                removed += 1;
            }
        }
    }

    if !export_running && !import_running {
        if let Ok(entries) = fs::read_dir(&transfer_root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if !name.ends_with(".tmp") && !name.ends_with(".partial") {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                if is_older_than(&meta, now, SCRATCH_TTL) && fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }
    }

    removed
}

fn read_undo_target(transfer_root: &Path) -> Option<String> {
    for rel in ["pending/undo.json", "staging/undo.json"] {
        let Ok(bytes) = fs::read(transfer_root.join(rel)) else {
            continue;
        };
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if let Some(backup) = val.get("backup").and_then(|v| v.as_str()) {
                return Some(backup.to_owned());
            }
        }
    }
    None
}

fn sweep_transfer_backups(home: &Path, now: SystemTime, import_running: bool) -> usize {
    if import_running {
        return 0;
    }
    let transfer_root = home.join(crate::state_transfer::DIR);
    let backups_dir = transfer_root.join("backups");
    let Ok(entries) = fs::read_dir(&backups_dir) else {
        return 0;
    };
    let protected_undo = read_undo_target(&transfer_root);
    let mut removed = 0usize;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if protected_undo.as_deref() == Some(name) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let journal_done = fs::read(path.join("journal.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("state").and_then(|s| s.as_str()).map(|s| s == "done"))
            .unwrap_or(false);
        let ttl = if journal_done {
            STATE_BACKUP_TTL
        } else {
            INCOMPLETE_BACKUP_TTL
        };
        if is_older_than(&meta, now, ttl) && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn sweep_command_journal(home: &Path, now: SystemTime) -> usize {
    let mut removed = 0usize;
    let current = home.join("tmp/command-journal");
    let legacy = home.join("command-journal");
    for dir in [&current, &legacy] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let ttl = if name.ends_with(".tmp") {
                TEMP_TTL
            } else if name.ends_with(".json") {
                JOURNAL_TTL
            } else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            if is_older_than(&meta, now, ttl) && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    if let Ok(meta) = fs::symlink_metadata(&legacy) {
        if meta.is_dir()
            && !meta.file_type().is_symlink()
            && fs::read_dir(&legacy)
                .ok()
                .is_some_and(|mut it| it.next().is_none())
        {
            let _ = fs::remove_dir(&legacy);
        }
    }
    removed
}

fn sweep_model_catalogs(home: &Path, now: SystemTime) -> usize {
    let dir = home.join("model-catalogs");
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let ttl = if name.ends_with(".tmp") {
            TEMP_TTL
        } else if name.ends_with(".json") {
            CATALOG_CACHE_TTL
        } else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if is_older_than(&meta, now, ttl) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn sweep_root_temps_and_junk(home: &Path, now: SystemTime) -> (usize, usize) {
    let mut legacy_removed = 0usize;
    let mut temp_removed = 0usize;

    // 1. Dead retired marker/lock files at root (zero active readers/writers).
    for dead_file in [
        ".workflow-dispatcher.lock",
        "data.db.workflow-dispatcher.lock",
        ".rushdino-state.json",
        ".shared-agent-definitions-v1",
    ] {
        if remove_regular_file(&home.join(dead_file)) {
            legacy_removed += 1;
        }
    }

    // 2. Retired `.locks/` directory (only if regular dir with no symlinks and nothing recent).
    let locks_dir = home.join(".locks");
    if let Ok(meta) = fs::symlink_metadata(&locks_dir) {
        if meta.is_dir() && !meta.file_type().is_symlink() {
            let safe_to_remove = fs::read_dir(&locks_dir).ok().is_some_and(|entries| {
                entries.flatten().all(|entry| {
                    fs::symlink_metadata(entry.path()).ok().is_some_and(|m| {
                        !m.file_type().is_symlink()
                            && m.is_file()
                            && is_older_than(&m, now, TEMP_TTL)
                    })
                })
            });
            if safe_to_remove && fs::remove_dir_all(&locks_dir).is_ok() {
                legacy_removed += 1;
            }
        }
    }

    // 3. Orphaned root atomic temp files (`config.tmp`, `config.toml.*.tmp`, `credentials.toml.*.tmp`).
    if let Ok(entries) = fs::read_dir(home) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let is_atomic_temp = name == "config.tmp"
                || (name.starts_with("config.toml.") && name.ends_with(".tmp"))
                || (name.starts_with("credentials.toml.") && name.ends_with(".tmp"));
            if !is_atomic_temp {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            if is_older_than(&meta, now, TEMP_TTL) && fs::remove_file(&path).is_ok() {
                temp_removed += 1;
            }
        }
    }

    // 4. macOS `.DS_Store` files in root and server-managed subdirectories.
    for rel in [
        ".DS_Store",
        "logs/.DS_Store",
        "tmp/.DS_Store",
        "updates/.DS_Store",
        "state-transfer/.DS_Store",
        "backups/.DS_Store",
        "model-catalogs/.DS_Store",
        "service/.DS_Store",
    ] {
        if remove_regular_file(&home.join(rel)) {
            legacy_removed += 1;
        }
    }

    (legacy_removed, temp_removed)
}

fn is_imported_filename(name: &str) -> bool {
    name.ends_with(".imported")
        || name
            .rsplit_once(".imported-")
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn sweep_old_imported_memory_files(home: &Path, now: SystemTime) -> usize {
    let mut removed = 0usize;

    // 1. Root `MEMORY.md.imported*`.
    if let Ok(entries) = fs::read_dir(home) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("MEMORY.md.imported") || !is_imported_filename(name) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.file_type().is_symlink()
                && meta.is_file()
                && is_older_than(&meta, now, IMPORTED_TTL)
                && fs::remove_file(&path).is_ok()
            {
                removed += 1;
            }
        }
    }

    // 2. `agents/*/MEMORY.md.imported*`.
    if let Ok(agents) = fs::read_dir(home.join("agents")) {
        for agent in agents.flatten() {
            let dir = agent.path();
            let Ok(meta) = fs::symlink_metadata(&dir) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if !name.starts_with("MEMORY.md.imported") || !is_imported_filename(name) {
                    continue;
                }
                let path = file.path();
                let Ok(fmeta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if !fmeta.file_type().is_symlink()
                    && fmeta.is_file()
                    && is_older_than(&fmeta, now, IMPORTED_TTL)
                    && fs::remove_file(&path).is_ok()
                {
                    removed += 1;
                }
            }
        }
    }

    // 3. `memory/**/*.imported*` and prune empty `memory/` folders bottom-up.
    let memory_dir = home.join("memory");
    removed += sweep_imported_dir_recursive(&memory_dir, now);
    if let Ok(meta) = fs::symlink_metadata(&memory_dir) {
        if meta.is_dir() && !meta.file_type().is_symlink() && is_dir_empty(&memory_dir) {
            let _ = fs::remove_dir(&memory_dir);
        }
    }

    removed
}

fn sweep_imported_dir_recursive(dir: &Path, now: SystemTime) -> usize {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(emeta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if emeta.file_type().is_symlink() {
            continue;
        }
        if emeta.is_dir() {
            removed += sweep_imported_dir_recursive(&path, now);
            if is_dir_empty(&path) {
                let _ = fs::remove_dir(&path);
            }
        } else if emeta.is_file()
            && entry.file_name().to_str().is_some_and(is_imported_filename)
            && is_older_than(&emeta, now, IMPORTED_TTL)
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

fn is_dir_empty(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .is_some_and(|mut it| it.next().is_none())
}

fn sweep_prefixed_dirs(root: &Path, prefix: &str, now: SystemTime, ttl: Duration) -> usize {
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(prefix) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        if is_older_than(&meta, now, ttl) && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn sweep_screenshots(home: &Path, now: SystemTime) -> usize {
    let dir = home.join("documents/screenshots");
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("png") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        if is_older_than(&meta, now, SCREENSHOT_TTL) && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Copy-truncate rotation preserves the open inode held by launchd/systemd `O_APPEND` descriptors.
fn rotate_server_log(home: &Path, max_log_bytes: u64) -> bool {
    let log_path = home.join("logs/rushdino.log");
    let Ok(meta) = fs::symlink_metadata(&log_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() <= max_log_bytes {
        return false;
    }
    let backup_path = home.join("logs/rushdino.log.1");
    let backup_tmp = home.join("logs/rushdino.log.1.tmp");
    if fs::copy(&log_path, &backup_tmp).is_err() {
        let _ = fs::remove_file(&backup_tmp);
        return false;
    }
    if fs::rename(&backup_tmp, &backup_path).is_err() {
        let _ = fs::remove_file(&backup_tmp);
        return false;
    }
    match fs::OpenOptions::new().write(true).open(&log_path) {
        Ok(file) => file.set_len(0).is_ok(),
        Err(_) => false,
    }
}

#[cfg(test)]
#[path = "housekeeping_tests.rs"]
mod tests;

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn sweep_db_backups_sorts_numeric_stamps_numerically() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let db_path = home.join("data.db");
        let backups = home.join("backups/db");
        fs::create_dir_all(&backups).unwrap();
        for stamp in ["9", "10", "11", "12"] {
            fs::write(backups.join(format!("data.db.pre-migrate-{stamp}")), b"db").unwrap();
        }
        let removed = sweep_db_backups(home, &db_path, SystemTime::now());
        assert_eq!(removed, 1);
        assert!(!backups.join("data.db.pre-migrate-9").exists());
        assert!(backups.join("data.db.pre-migrate-10").is_file());
        assert!(backups.join("data.db.pre-migrate-11").is_file());
        assert!(backups.join("data.db.pre-migrate-12").is_file());
    }

    #[tokio::test]
    async fn prune_stale_local_jobs_deletes_only_old_terminal_rows() {
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO spaces (id, name, path, managed) VALUES ('sp1', 'My Space', '', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (id, state, age, expires_offset) in [
            ("old-exp", "expired", "-8 days", "-7 days"),
            ("old-done", "completed", "-8 days", "-7 days"),
            ("old-cancel", "cancelled", "-8 days", "-7 days"),
            ("old-inv", "invalidated", "-8 days", "-7 days"),
            ("old-wait", "waiting_for_device", "-8 days", "+1 days"),
            ("old-wait-exp", "waiting_for_device", "-1 days", "-1 hours"),
            ("old-run-exp", "running", "-1 days", "-1 hours"),
            ("new-done", "completed", "-1 days", "+1 days"),
        ] {
            sqlx::query(
                "INSERT INTO space_local_jobs (id, space_id, operation_id, local_id, path, size, modified_at, grant_hash, state, created_at, expires_at) \
                 VALUES (?, 'sp1', ?, 'loc', 'a.md', 1, 'm', 'tok', ?, datetime('now', ?), datetime('now', ?))",
            )
            .bind(id)
            .bind(id)
            .bind(state)
            .bind(age)
            .bind(expires_offset)
            .execute(&pool)
            .await
            .unwrap();
        }

        let deleted = prune_stale_local_jobs(&pool).await.unwrap();
        assert_eq!(deleted, 4);
        let remaining: Vec<(String, String)> =
            sqlx::query_as("SELECT id, state FROM space_local_jobs ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            remaining,
            vec![
                ("new-done".to_owned(), "completed".to_owned()),
                ("old-run-exp".to_owned(), "expired".to_owned()),
                ("old-wait".to_owned(), "waiting_for_device".to_owned()),
                ("old-wait-exp".to_owned(), "expired".to_owned()),
            ]
        );
    }
}
