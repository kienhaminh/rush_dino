use super::{ResultArchive, StoreError, MAX_ARCHIVE_BYTES};
use std::path::Path;

pub(super) async fn publish(root: &Path, archive: &ResultArchive) -> Result<(), StoreError> {
    archive.validate(None)?;
    tokio::fs::create_dir_all(root)
        .await
        .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    }
    let final_path = archive.key_path(root);
    let temporary = root.join(format!(".pending-{}.tmp", uuid::Uuid::new_v4()));
    let bytes =
        serde_json::to_vec(archive).map_err(|_| StoreError::Invalid("invalid_result_archive"))?;
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(StoreError::Invalid("result_archive_too_large"));
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .await
        .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    use tokio::io::AsyncWriteExt;
    file.write_all(&bytes)
        .await
        .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    file.sync_all()
        .await
        .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    drop(file);
    match tokio::fs::hard_link(&temporary, &final_path).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = tokio::fs::read(&final_path)
                .await
                .map_err(|_| StoreError::Conflict("result_archive_conflict"))?;
            if existing != bytes {
                let _ = tokio::fs::remove_file(&temporary).await;
                return Err(StoreError::Conflict("result_archive_conflict"));
            }
        }
        Err(_) => {
            let _ = tokio::fs::remove_file(&temporary).await;
            return Err(StoreError::Invalid("result_archive_unavailable"));
        }
    }
    let _ = tokio::fs::remove_file(&temporary).await;
    tokio::task::spawn_blocking({
        let root = root.to_path_buf();
        move || std::fs::File::open(root).and_then(|directory| directory.sync_all())
    })
    .await
    .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?
    .map_err(|_| StoreError::Invalid("result_archive_unavailable"))?;
    Ok(())
}

pub(super) async fn quarantine(root: &Path, path: &Path, reason: &str) -> Result<(), StoreError> {
    let quarantine = root.join("quarantine");
    tokio::fs::create_dir_all(&quarantine)
        .await
        .map_err(|_| StoreError::Invalid("result_archive_quarantine_unavailable"))?;
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Err(StoreError::Corrupt("result archive path"));
    };
    let target = quarantine.join(format!(
        "{}-{reason}-{}.quarantined",
        name,
        uuid::Uuid::new_v4()
    ));
    tokio::fs::rename(path, target)
        .await
        .map_err(|_| StoreError::Invalid("result_archive_quarantine_unavailable"))
}
