//! Periodic housekeeping for ephemeral files, expired backups, stale caches, orphaned atomic
//! temps, OS junk, rotated logs, and old browser screenshots under the
//! runtime home (`~/.rushdino/`).
//!
//! Active databases, active lockfiles, configuration, credentials, TLS keys, and durable user
//! assets (`work/uploads/`, `documents/images/`, `documents/videos/`, `space-files/`, `agents/`,
//! `skills/`, and root markdown files) are never removed automatically.

use std::{
    fs,
    path::Path,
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

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HousekeepingReport {
    pub uploads_removed: usize,
    pub telegram_media_removed: usize,
    pub skipped_versions_migrated: bool,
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
            + usize::from(self.skipped_versions_migrated)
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

    let mut report = tokio::task::spawn_blocking(move || HousekeepingReport {
        uploads_removed: 0,
        telegram_media_removed: crate::telegram::media_cache::prune_home(&home),
        skipped_versions_migrated: migrate_legacy_skipped_versions(&home),
        db_backups_removed: rushdino_common::db::prune_migration_backups(
            &db_path,
            now.checked_sub(DB_BACKUP_TTL),
        ),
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
        temp_files_removed: sweep_root_temps_and_junk(&home, now),
        screenshots_removed: sweep_screenshots(&home, now),
        log_rotated: rotate_server_log(&home, max_log_bytes),
    })
    .await
    .unwrap_or_default();

    report.uploads_removed = uploads_removed;
    report.transfer_exports_removed = transfer_exports_removed;

    if report.total_cleaned() > 0 || report.log_rotated {
        tracing::info!(
            uploads_removed = report.uploads_removed,
            telegram_media_removed = report.telegram_media_removed,
            skipped_versions_migrated = report.skipped_versions_migrated,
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
        return false;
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

/// Expires abandoned `waiting_for_device` / `running` jobs whose deadline has passed,
/// then deletes terminal (`expired`, `completed`, `cancelled`, `invalidated`) `space_local_jobs`
/// rows older than 7 days. Preserve confirmed saves awaiting publication
/// and the evidence required by an unfinished Board handoff.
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
           AND created_at <= datetime('now', '-7 days')
           AND NOT (state='completed' AND origin_run_id IS NOT NULL AND link_handled=0 AND (
               EXISTS(SELECT 1 FROM ready_save_links WHERE id=space_local_jobs.id)
               OR EXISTS(SELECT 1 FROM tasks t WHERE
                   (t.coordinator_run_id=space_local_jobs.origin_run_id OR t.admission_run_id=space_local_jobs.origin_run_id)
                   AND t.revision=1 AND (t.status NOT IN ('done','cancelled') OR EXISTS(
                       SELECT 1 FROM task_deliveries d WHERE d.task_id=t.task_id AND d.revision=t.revision
                           AND d.question_id IS NULL AND d.status IN ('pending','sending'))))))",
    )
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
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
    sweep_json_cache(&home.join("tmp/command-journal"), now, JOURNAL_TTL)
}

fn sweep_model_catalogs(home: &Path, now: SystemTime) -> usize {
    sweep_json_cache(&home.join("model-catalogs"), now, CATALOG_CACHE_TTL)
}

fn sweep_json_cache(dir: &Path, now: SystemTime, json_ttl: Duration) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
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
            json_ttl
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

fn sweep_root_temps_and_junk(home: &Path, now: SystemTime) -> usize {
    let mut temp_removed = 0usize;

    // Orphaned root atomic temp files (`config.tmp`, `config.toml.*.tmp`, `credentials.toml.*.tmp`).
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

    // macOS `.DS_Store` files in root and server-managed subdirectories.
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
            temp_removed += 1;
        }
    }

    temp_removed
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
