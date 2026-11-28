use super::*;

#[cfg(windows)]
#[test]
fn unsupported_scan_reports_failure() {
    let root = tempfile::tempdir().unwrap();
    let scanner = DiskScanner::new(root.path().to_path_buf(), None);
    scanner.run("2026-01-01T00:00:00Z".into(), Arc::new(Progress::default()));
    let status = scanner.status(&scanner.state());
    assert_eq!(status["state"], "failed");
    assert_eq!(status["error"], "disk scanning is not supported on Windows");
}

#[cfg(unix)]
#[test]
fn test_snapshot_save_and_load() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("scan_root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("file1.bin"), vec![0u8; 2 << 20]).unwrap();
    fs::write(root.join("file2.bin"), vec![0u8; 1 << 20]).unwrap();

    let snapshot_file = temp.path().join("snapshot.json");
    let scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));

    // Initially no snapshot exists
    let initial_status = scanner.status(&scanner.state());
    assert_eq!(initial_status["state"], "idle");

    // Run scan synchronously by calling run directly
    let progress = Arc::new(Progress::default());
    scanner.run("2026-10-06T12:00:00Z".into(), progress);

    // Snapshot file should now exist on disk
    assert!(snapshot_file.exists());

    // A new scanner instance pointing to the same snapshot file loads the snapshot
    let loaded_scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));
    let loaded_status = loaded_scanner.status(&loaded_scanner.state());
    assert_eq!(loaded_status["state"], "done");
    assert_eq!(loaded_status["entries"], 3); // root dir + 2 files

    // Usage works on the loaded scanner without running a scan
    let usage = loaded_scanner.usage(None).unwrap();
    assert_eq!(usage["scan"]["state"], "done");
    let children = usage["children"].as_array().unwrap();
    assert_eq!(children.len(), 2);
}

#[cfg(unix)]
#[test]
fn test_snapshot_different_root_ignored() {
    let temp = tempfile::tempdir().unwrap();
    let root1 = temp.path().join("root1");
    let root2 = temp.path().join("root2");
    fs::create_dir_all(&root1).unwrap();
    fs::create_dir_all(&root2).unwrap();
    fs::write(root1.join("a.bin"), vec![0u8; 1 << 20]).unwrap();

    let snapshot_file = temp.path().join("snapshot.json");
    let scanner1 = DiskScanner::new(root1.clone(), Some(snapshot_file.clone()));
    scanner1.run("2026-10-06T12:00:00Z".into(), Arc::new(Progress::default()));

    // Scanner 2 has a different root, so it ignores root1's snapshot
    let scanner2 = DiskScanner::new(root2, Some(snapshot_file));
    let status2 = scanner2.status(&scanner2.state());
    assert_eq!(status2["state"], "idle");
}

#[cfg(unix)]
#[test]
fn test_rescan_updates_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("initial.bin"), vec![0u8; 1 << 20]).unwrap();

    let snapshot_file = temp.path().join("snapshot.json");
    let scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));
    scanner.run("2026-10-06T12:00:00Z".into(), Arc::new(Progress::default()));

    // Add a new file and rescan
    fs::write(root.join("added.bin"), vec![0u8; 2 << 20]).unwrap();
    scanner.run("2026-10-06T12:05:00Z".into(), Arc::new(Progress::default()));

    // New scanner loads the updated snapshot with the added file
    let reloaded = DiskScanner::new(root, Some(snapshot_file));
    let usage = reloaded.usage(None).unwrap();
    let names: Vec<&str> = usage["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"added.bin"));
    assert!(names.contains(&"initial.bin"));
}
