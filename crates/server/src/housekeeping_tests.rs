use super::*;
use crate::uploads::{StartUploadRequest, UploadFile};

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

#[tokio::test]
async fn housekeeping_leaves_retired_layouts_and_rollback_data_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let db_path = dir.path().join("external/custom.db");
    let paths = [
        "upload-staging/old/file.bin",
        "tmp/telegram-media/old.bin",
        "service/before-release-20261216/credentials.toml",
        "service/before-release-20261216/data.db",
        ".workflow-dispatcher.lock",
        "data.db.workflow-dispatcher.lock",
        ".rushdino-state.json",
        ".shared-agent-definitions-v1",
        ".locks/temp-write.lock",
        "MEMORY.md.imported",
        "memory/daily/2026-01-01.md.imported",
        "agents/scout/MEMORY.md.imported-2",
        "data.db.pre-release-20261216",
        "data.db.release-20261216",
        "data.db.migration-archive-20261216",
        "data-before-folder-spaces-20261207T100304Z-abc.db",
        "command-journal/legacy.json",
        "state-transfer/staging/leftover",
    ];
    for rel in paths {
        write_file(&home.join(rel), rel.as_bytes());
    }
    let external_backup = db_path.with_extension("db.pre-baseline-20261216");
    write_file(&external_backup, b"keep");
    let report = run_once_with_now(
        &home,
        &db_path,
        &UploadRegistry::default(),
        &TransferJobs::default(),
        SystemTime::now() + Duration::from_secs(31 * 24 * 60 * 60),
        MAX_LOG_BYTES,
    )
    .await;
    assert_eq!(report.total_cleaned(), 0);
    for rel in paths {
        assert_eq!(fs::read_to_string(home.join(rel)).unwrap(), rel);
    }
    assert_eq!(fs::read(external_backup).unwrap(), b"keep");
}

#[test]
fn skipped_version_migration_preserves_both_files_on_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("skipped_versions.json");
    let target = rushdino_common::updates::skipped_versions_path(home);
    write_file(&source, br#"["0.1.0"]"#);
    write_file(&target, br#"["0.2.0"]"#);
    assert!(!migrate_legacy_skipped_versions(home));
    assert_eq!(fs::read(source).unwrap(), br#"["0.1.0"]"#);
    assert_eq!(fs::read(target).unwrap(), br#"["0.2.0"]"#);
}

#[tokio::test]
async fn housekeeping_cleans_stale_artifacts_and_preserves_live_and_durable_data() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let db_path = home.join("data.db");
    let uploads = UploadRegistry::default();
    let transfers = TransferJobs::default();

    // Active DB, config, locks, and user files must always survive.
    write_file(&db_path, b"live-db");
    write_file(&home.join("data.db-wal"), b"wal");
    write_file(&home.join("data.db-shm"), b"shm");
    write_file(&home.join("config.toml"), b"port = 3000\n");
    write_file(&home.join("config.lock"), b"");
    write_file(&home.join("credentials.toml"), b"secret = 1\n");
    write_file(&home.join("service/server.lock"), b"");
    write_file(&home.join("service/desktop-start.lock"), b"");
    write_file(&home.join("updates/manager.lock"), b"");
    write_file(&home.join("SOUL.md"), b"soul");

    // 1. Live upload stays; orphaned upload dir is removed.
    let live = uploads
        .start(
            home,
            StartUploadRequest {
                space_id: None,
                parent: String::new(),
                files: vec![UploadFile {
                    path: "live.txt".into(),
                    size: 4,
                }],
                folders: vec![],
                state_import: false,
            },
        )
        .await
        .unwrap();
    let orphan_upload = home.join("tmp/uploads/upl_orphan");
    write_file(&orphan_upload.join("stale.bin"), b"old");

    // 2. OS junk, skipped-version migration and temporary configuration.
    write_file(&home.join(".DS_Store"), b"ds");
    write_file(&home.join("logs/.DS_Store"), b"ds");
    write_file(
        &home.join("skipped_versions.json"),
        r#"["0.1.0"]"#.as_bytes(),
    );
    write_file(&home.join("config.tmp"), b"orphan");

    // 3. Expired migration backup.
    write_file(
        &home.join("backups/db/data.db.pre-migrate-20200101000000"),
        b"old",
    );
    // 4. Stale transfer export, scratch dirs, and expired backups.
    let stale_export = home.join("state-transfer/exports/exp_old.rdstate");
    write_file(&stale_export, b"bundle");
    let export_scratch = home.join("state-transfer/export-orphan");
    write_file(&export_scratch.join("data.db"), b"db");
    let incoming_scratch = home.join("state-transfer/pending/incoming-orphan");
    write_file(&incoming_scratch.join("part"), b"part");
    write_file(&home.join("state-transfer/orphan.partial"), b"p");
    write_file(
        &home.join("state-transfer/backups/20260101-done/journal.json"),
        br#"{"state":"done"}"#,
    );
    write_file(
        &home.join("state-transfer/backups/20260102-broken/journal.json"),
        br#"{"state":"moving"}"#,
    );

    // 5. Stale update temps and rollback backups (when installing.json/failure.json are absent).
    let dl_tmp = home.join("updates/.download-abc.tmp");
    let old_staging_tmp = home.join("updates/.staging-def");
    let preflight = home.join("updates/preflight.db");
    let rollback = home.join("updates/rollback.db");
    let prev_bin = home.join("updates/rushdino-previous");
    let orphan_bin = home.join("updates/rushdino-0.1.0-macos-aarch64");
    write_file(&dl_tmp, b"partial");
    write_file(&old_staging_tmp, b"partial");
    write_file(&preflight, b"db");
    write_file(&rollback, b"old-rollback");
    write_file(&prev_bin, b"old-bin");
    write_file(&orphan_bin, b"orphan-bin");

    // 6. Command journal & stale model catalog cache.
    write_file(&home.join("tmp/command-journal/req1.json"), b"{}");
    write_file(&home.join("tmp/command-journal/req2.tmp"), b"{}");
    write_file(&home.join("model-catalogs/openrouter-abc.json"), b"{}");
    write_file(&home.join("model-catalogs/openrouter-abc.tmp"), b"{}");

    // 7. Screenshot PNG older than TTL; durable assets must stay untouched.
    let old_shot = home.join("documents/screenshots/old.png");
    let durable_image = home.join("documents/images/generated.png");
    let durable_upload = home.join("work/uploads/brief.pdf");
    write_file(&old_shot, b"png");
    write_file(&durable_image, b"keep");
    write_file(&durable_upload, b"keep");

    // 8. Oversized server log triggers copy-truncate rotation.
    let log_path = home.join("logs/rushdino.log");
    write_file(&log_path, b"0123456789abcdef");

    // Run with a future `now` beyond all TTLs (31 days) and a small log cap.
    let future = SystemTime::now() + Duration::from_secs(31 * 24 * 60 * 60);
    let report = run_once_with_now(home, &db_path, &uploads, &transfers, future, 8).await;

    assert_eq!(report.uploads_removed, 1);
    assert_eq!(report.db_backups_removed, 1);
    assert_eq!(report.update_backups_removed, 3);
    assert_eq!(report.update_temps_removed, 3);
    assert_eq!(report.transfer_scratch_removed, 3);
    assert_eq!(report.transfer_backups_removed, 2);
    assert_eq!(report.journal_entries_removed, 2);
    assert_eq!(report.catalog_caches_removed, 2);
    assert_eq!(report.temp_files_removed, 3);
    assert_eq!(report.screenshots_removed, 1);
    assert!(report.skipped_versions_migrated);
    assert!(report.log_rotated);

    // Cleaned paths are gone.
    assert!(!orphan_upload.exists());
    assert!(!home.join(".DS_Store").exists());
    assert!(!home.join("logs/.DS_Store").exists());
    assert!(!home.join("skipped_versions.json").exists());
    assert_eq!(
        fs::read_to_string(home.join("updates/skipped-versions.json")).unwrap(),
        r#"["0.1.0"]"#
    );
    assert!(!home.join("config.tmp").exists());
    assert!(!home
        .join("backups/db/data.db.pre-migrate-20200101000000")
        .exists());
    assert!(!export_scratch.exists());
    assert!(!incoming_scratch.exists());
    assert!(!home.join("state-transfer/orphan.partial").exists());
    assert!(!home.join("state-transfer/backups/20260101-done").exists());
    assert!(!home.join("state-transfer/backups/20260102-broken").exists());
    assert!(!dl_tmp.exists());
    assert!(!old_staging_tmp.exists());
    assert!(!preflight.exists());
    assert!(!rollback.exists());
    assert!(!prev_bin.exists());
    assert!(!orphan_bin.exists());
    assert!(!home.join("tmp/command-journal/req1.json").exists());
    assert!(!home.join("model-catalogs/openrouter-abc.json").exists());
    assert!(!old_shot.exists());

    // Live, locked, and durable files survived.
    assert!(home.join("tmp/uploads").join(&live.id).is_dir());
    assert!(db_path.is_file());
    assert!(home.join("data.db-wal").is_file());
    assert!(home.join("data.db-shm").is_file());
    assert!(home.join("config.toml").is_file());
    assert!(home.join("config.lock").is_file());
    assert!(home.join("credentials.toml").is_file());
    assert!(home.join("service/server.lock").is_file());
    assert!(home.join("service/desktop-start.lock").is_file());
    assert!(home.join("updates/manager.lock").is_file());
    assert!(home.join("SOUL.md").is_file());
    assert!(durable_image.is_file());
    assert!(durable_upload.is_file());
    // Stale export uses SystemTime::elapsed() inside sweep_exports; fresh file remains.
    assert!(stale_export.is_file());
    assert_eq!(
        fs::read(home.join("logs/rushdino.log.1")).unwrap(),
        b"0123456789abcdef"
    );
    assert_eq!(fs::read(&log_path).unwrap(), b"");
}

#[test]
fn update_backups_preserved_on_failure_and_pending_binary_kept() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let rollback = home.join("updates/rollback.db");
    let failure = home.join("updates/failure.json");
    let pending_bin = rushdino_common::updates::staged_binary_path(home, "9.9.9");
    let pending_meta = home.join("updates/pending.json");
    let orphan_bin = rushdino_common::updates::staged_binary_path(home, "1.0.0");
    write_file(&rollback, b"db");
    write_file(&failure, b"{}");
    write_file(&pending_bin, b"new");
    write_file(&orphan_bin, b"old");
    write_file(
        &pending_meta,
        &serde_json::to_vec(&serde_json::json!({
            "version": "9.9.9",
            "path": pending_bin,
            "sha256": "00".repeat(32)
        }))
        .unwrap(),
    );

    let future = SystemTime::now() + UPDATE_BACKUP_TTL + Duration::from_secs(60);
    assert_eq!(sweep_update_backups(home, future), 1);
    assert!(
        rollback.is_file(),
        "rollback.db kept while failure.json exists"
    );
    assert!(pending_bin.is_file(), "pending binary kept");
    assert!(!orphan_bin.exists(), "orphaned release binary removed");
}

#[test]
fn transfer_backups_respect_undo_target_and_active_import() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let undo_backup = home.join("state-transfer/backups/keep-me/journal.json");
    let old_done = home.join("state-transfer/backups/old-done/journal.json");
    let old_broken = home.join("state-transfer/backups/old-broken/journal.json");
    write_file(&undo_backup, br#"{"state":"done"}"#);
    write_file(&old_done, br#"{"state":"done"}"#);
    write_file(&old_broken, br#"{"state":"moving"}"#);
    write_file(
        &home.join("state-transfer/pending/undo.json"),
        br#"{"backup":"keep-me"}"#,
    );

    let future = SystemTime::now() + STATE_BACKUP_TTL + Duration::from_secs(60);
    assert_eq!(sweep_transfer_backups(home, future, true), 0);
    assert_eq!(sweep_transfer_backups(home, future, false), 2);
    assert!(undo_backup.is_file());
    assert!(!old_done.exists());
    assert!(!old_broken.exists());
}

#[test]
fn db_backups_cap_keeps_three_newest_even_when_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let db_path = home.join("data.db");
    for stamp in [
        "9",
        "10",
        "11",
        "12",
        "20261201000000",
        "20261202000000",
        "20261203000000",
        "20261204000000",
        "20261205000000",
    ] {
        write_file(
            &home.join(format!("backups/db/data.db.pre-migrate-{stamp}")),
            b"db",
        );
    }
    let removed = rushdino_common::db::prune_migration_backups(&db_path, None);
    assert_eq!(removed, 2);
    for kept in ["9", "10", "11", "12"] {
        assert!(home
            .join(format!("backups/db/data.db.pre-migrate-{kept}"))
            .is_file());
    }
    for gone in ["20261201000000", "20261202000000"] {
        assert!(!home
            .join(format!("backups/db/data.db.pre-migrate-{gone}"))
            .exists());
    }
    assert!(home
        .join("backups/db/data.db.pre-migrate-20261205000000")
        .is_file());
}

#[tokio::test]
async fn prune_stale_local_jobs_deletes_only_old_terminal_rows() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO spaces (id, name, path, managed) VALUES ('sp1', 'My Space', '', 1)")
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

#[test]
fn sweep_update_temps_keeps_preflight_db_while_installing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let preflight = home.join("updates/preflight.db");
    let installing = home.join("updates/installing.json");
    write_file(&preflight, b"db");
    write_file(&installing, b"{}");

    let future = SystemTime::now() + TEMP_TTL + Duration::from_secs(60);
    assert_eq!(sweep_update_temps(home, future), 0);
    assert!(preflight.is_file());
}

#[test]
fn sweep_transfer_scratch_respects_active_jobs_and_legacy_pending_markers() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let export_dir = home.join("state-transfer/export-1");
    let incoming_dir = home.join("state-transfer/pending/incoming-1");
    let legacy_pending = home.join("state-transfer/staging/ready/pending.json");
    write_file(&export_dir.join("data.db"), b"db");
    write_file(&incoming_dir.join("data.db"), b"db");
    write_file(&legacy_pending, b"{}");

    let future = SystemTime::now() + SCRATCH_TTL + Duration::from_secs(60);
    assert_eq!(sweep_transfer_scratch(home, future, true, true), 0);
    assert!(export_dir.is_dir());
    assert!(incoming_dir.is_dir());
    assert!(legacy_pending.is_file());

    // Even when imports are idle, a legacy staging dir holding ready/pending.json is preserved.
    assert_eq!(sweep_transfer_scratch(home, future, false, false), 2);
    assert!(!export_dir.exists());
    assert!(!incoming_dir.exists());
    assert!(legacy_pending.is_file());
}

#[cfg(unix)]
#[test]
fn copy_truncate_rotation_preserves_inode_and_skips_symlinks() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let log_path = home.join("logs/rushdino.log");
    write_file(&log_path, b"first-line-longer-than-cap");
    let before_ino = fs::metadata(&log_path).unwrap().ino();

    assert!(rotate_server_log(home, 8));
    let after_ino = fs::metadata(&log_path).unwrap().ino();
    assert_eq!(
        before_ino, after_ino,
        "inode must remain stable for O_APPEND"
    );
    assert_eq!(
        fs::read(home.join("logs/rushdino.log.1")).unwrap(),
        b"first-line-longer-than-cap"
    );
    assert_eq!(fs::read(&log_path).unwrap(), b"");

    // Symlink must not be rotated or followed.
    let target = home.join("real.log");
    write_file(&target, b"0123456789abcdef");
    fs::remove_file(&log_path).unwrap();
    std::os::unix::fs::symlink(&target, &log_path).unwrap();
    assert!(!rotate_server_log(home, 4));
    assert_eq!(fs::read(&target).unwrap(), b"0123456789abcdef");
}

#[cfg(unix)]
#[test]
fn housekeeping_skips_symlinks_for_updates_and_screenshots() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let outside = home.join("outside");
    write_file(&outside.join("keep.txt"), b"keep");
    fs::create_dir_all(home.join("documents/screenshots")).unwrap();
    std::os::unix::fs::symlink(outside.join("keep.txt"), home.join("skipped_versions.json"))
        .unwrap();
    std::os::unix::fs::symlink(
        outside.join("keep.txt"),
        home.join("documents/screenshots/link.png"),
    )
    .unwrap();

    let future = SystemTime::now() + SCREENSHOT_TTL + Duration::from_secs(60);
    assert!(!migrate_legacy_skipped_versions(home));
    assert!(home.join("skipped_versions.json").is_symlink());
    assert_eq!(sweep_screenshots(home, future), 0);
    assert!(outside.join("keep.txt").is_file());
}
