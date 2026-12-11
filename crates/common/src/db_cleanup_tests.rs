use super::*;
use std::os::windows::fs::OpenOptionsExt;

fn locked_file(path: &Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(path)
        .unwrap()
}

#[tokio::test]
async fn cleanup_waits_for_a_windows_sharing_handle_to_close() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.db");
    std::fs::write(&path, b"old database").unwrap();
    let handle = locked_file(&path);
    assert_eq!(
        std::fs::remove_file(&path).unwrap_err().raw_os_error(),
        Some(32)
    );
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        drop(handle);
    });
    remove_database_file(&path).await.unwrap();
    release.await.unwrap();
    assert!(!path.exists());
    remove_database_file(&path).await.unwrap();
}

#[tokio::test]
async fn cleanup_refuses_a_persistently_locked_database_without_changing_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.db");
    std::fs::write(&path, b"preserve database").unwrap();
    let handle = locked_file(&path);
    let error = remove_database_file(&path).await.unwrap_err();
    assert_eq!(error.raw_os_error(), Some(32));
    assert_eq!(std::fs::read(&path).unwrap(), b"preserve database");
    drop(handle);
}
