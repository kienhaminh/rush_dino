use super::{
    io::{publish, quarantine},
    ArchiveKind, ResultArchive, StoreError,
};
use crate::orchestration::{
    cancel_service::barrier, launch_window::LaunchWindow, OrchestrationService,
};

impl OrchestrationService {
    pub(in crate::orchestration) async fn publish_result_archive(
        &self,
        archive: &ResultArchive,
    ) -> Result<(), StoreError> {
        publish(&self.result_archive_root, archive).await?;
        if let Some(directory) = self.barrier_dir() {
            barrier(Some(&directory), "result-archive-before-registration").await;
            self.fault("crash-after-result-archive");
        }
        Ok(())
    }

    /// Recover only validated archive files. Unowned launch windows are held across
    /// observation and registration so a background pass cannot consume a live result.
    pub(in crate::orchestration) async fn recover_result_archives(&self) -> Result<(), StoreError> {
        let _window = LaunchWindow::open(&self.launch_gate).await;
        let after = self
            .archive_audit_cursor
            .load(std::sync::atomic::Ordering::Relaxed);
        let (pending, registered) = self.store.recoverable_result_archives(after).await?;
        let next_cursor = registered
            .last()
            .map_or(0, |candidate| candidate.audit_cursor);
        for candidate in pending {
            if self.owned(&candidate.invocation_id) {
                continue;
            }
            let path = ResultArchive::path_for(&self.result_archive_root, &candidate.invocation_id);
            if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
                self.store
                    .record_result_archive_issue(
                        &candidate.invocation_id,
                        "result_archive_missing",
                        None,
                        None,
                    )
                    .await?;
                continue;
            }
            let archive = match ResultArchive::read(&path).await {
                Ok(archive) => archive,
                Err(_) => {
                    quarantine(&self.result_archive_root, &path, "invalid").await?;
                    self.store
                        .record_result_archive_issue(
                            &candidate.invocation_id,
                            "result_archive_invalid",
                            None,
                            None,
                        )
                        .await?;
                    continue;
                }
            };
            if archive.invocation_id != candidate.invocation_id
                || archive.owner_id != candidate.owner_id
                || archive.work_id != candidate.work_id
                || archive.kind_str() != candidate.kind
            {
                quarantine(&self.result_archive_root, &path, "identity-conflict").await?;
                self.store
                    .record_result_archive_issue(
                        &candidate.invocation_id,
                        "result_archive_identity_conflict",
                        Some(&archive.archive_id),
                        Some(&archive.payload_digest),
                    )
                    .await?;
                continue;
            }
            let registered_result = match archive.kind {
                ArchiveKind::Probe => self.store.finish_invocation_archive(&archive).await,
                ArchiveKind::Coding => match self.validate_coding_archive(&archive).await {
                    Ok(()) => self.store.finish_coding_archive(&archive).await,
                    Err(error) => Err(error),
                },
                ArchiveKind::Planning => {
                    match self.store.revalidate_planning_archive(&archive).await {
                        Ok(false) => Err(StoreError::Corrupt("planning archive policy mismatch")),
                        Ok(true) => self
                            .store
                            .finish_planning_archive(&archive, true)
                            .await
                            .map(|_| ()),
                        Err(error) if matches!(error, StoreError::Unavailable(_)) => {
                            return Err(error)
                        }
                        Err(error) => Err(error),
                    }
                }
            };
            if let Err(error) = registered_result {
                if matches!(error, StoreError::Unavailable(_)) {
                    return Err(error);
                }
                quarantine(&self.result_archive_root, &path, "conflict").await?;
                self.store
                    .record_result_archive_issue(
                        &candidate.invocation_id,
                        "result_archive_conflict",
                        Some(&archive.archive_id),
                        Some(&archive.payload_digest),
                    )
                    .await?;
            }
        }
        // Audit a bounded page of registered evidence, continuing across the entire history. A bad file
        // never alters its committed DB result; the original digest remains visible.
        for candidate in registered {
            let path = ResultArchive::path_for(&self.result_archive_root, &candidate.invocation_id);
            if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
                self.store
                    .record_result_archive_issue(
                        &candidate.invocation_id,
                        "registered_archive_missing",
                        candidate.archive_id.as_deref(),
                        candidate.payload_digest.as_deref(),
                    )
                    .await?;
                continue;
            }
            let archive = match ResultArchive::read(&path).await {
                Ok(archive) => archive,
                Err(_) => {
                    quarantine(&self.result_archive_root, &path, "registered-invalid").await?;
                    self.store
                        .record_result_archive_issue(
                            &candidate.invocation_id,
                            "registered_archive_invalid",
                            candidate.archive_id.as_deref(),
                            candidate.payload_digest.as_deref(),
                        )
                        .await?;
                    continue;
                }
            };
            if Some(archive.archive_id.as_str()) != candidate.archive_id.as_deref()
                || Some(archive.payload_digest.as_str()) != candidate.payload_digest.as_deref()
                || archive.owner_id != candidate.owner_id
                || archive.work_id != candidate.work_id
                || archive.kind_str() != candidate.kind
                || Some(archive.process_identity_json()?.as_str())
                    != candidate.process_identity_json.as_deref()
            {
                quarantine(&self.result_archive_root, &path, "registered-conflict").await?;
                self.store
                    .record_result_archive_issue(
                        &candidate.invocation_id,
                        "registered_archive_conflict",
                        candidate.archive_id.as_deref(),
                        candidate.payload_digest.as_deref(),
                    )
                    .await?;
            }
        }
        self.archive_audit_cursor
            .store(next_cursor, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}
