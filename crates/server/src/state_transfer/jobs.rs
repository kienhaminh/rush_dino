//! Exports and imports a desktop starts over the API run in the background; it asks for their
//! status until they finish. An import that staged restarts the server, which applies it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use rushdino_common::{AppError, Result};
use serde::Serialize;
use sqlx::SqlitePool;

use super::{exports_dir, BundleKey, ExportOptions, ImportMode, ImportTarget, Manifest};

/// Exports kept for download at most this long.
const EXPORT_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a staged import waits before the restart, so its status can still be read.
const RESTART_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum JobStatus {
    Running,
    /// An export can be downloaded.
    Ready,
    /// An import checked out; the server restarts to apply it.
    Staged,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: &'static str,
    pub status: JobStatus,
    pub manifest: Option<Manifest>,
    /// The export's size, once ready.
    pub bytes: Option<u64>,
    pub notes: Vec<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct TransferJobs {
    jobs: Mutex<HashMap<String, Job>>,
}

impl TransferJobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.lock().get_mut(id) {
            change(job);
        }
    }

    fn begin(&self, kind: &'static str, prefix: &str) -> Result<Job> {
        let mut jobs = self.lock();
        if jobs.values().any(|job| job.status == JobStatus::Running) {
            return Err(AppError::Conflict(
                "another export or import is running; wait for it to finish".into(),
            ));
        }
        let job = Job {
            id: format!("{prefix}_{}", uuid::Uuid::new_v4().simple()),
            kind,
            status: JobStatus::Running,
            manifest: None,
            bytes: None,
            notes: Vec::new(),
            error: None,
        };
        jobs.insert(job.id.clone(), job.clone());
        Ok(job)
    }

    #[cfg(test)]
    pub(super) fn begin_for_tests(&self, kind: &'static str, prefix: &str) -> Result<Job> {
        self.begin(kind, prefix)
    }

    pub fn get(&self, id: &str) -> Result<Job> {
        self.lock()
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("no export or import `{id}`")))
    }

    /// Starts writing an export of `home` (database `pool`) opened by `key`.
    pub fn start_export(
        self: &Arc<Self>,
        home: PathBuf,
        pool: Arc<SqlitePool>,
        key: BundleKey,
        options: ExportOptions,
        server_name: String,
    ) -> Result<(Job, tokio::sync::oneshot::Receiver<bool>)> {
        let dir = exports_dir(&home)?;
        sweep_exports(&dir);
        let job = self.begin("export", "exp")?;
        let jobs = self.clone();
        let id = job.id.clone();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let out = dir.join(format!("{id}.rdstate"));
            let result = super::export_bundle(&home, &pool, &out, key, options, server_name).await;
            let ok = result.is_ok();
            let bytes = std::fs::metadata(&out).map(|meta| meta.len()).ok();
            jobs.update(&id, |job| match result {
                Ok(manifest) => {
                    job.status = JobStatus::Ready;
                    job.manifest = Some(manifest);
                    job.bytes = bytes;
                }
                Err(error) => {
                    job.status = JobStatus::Failed;
                    job.error = Some(error.to_string());
                }
            });
            let _ = done_tx.send(ok);
        });
        Ok((job, done_rx))
    }

    /// The file of a finished export.
    pub fn export_file(&self, home: &Path, id: &str) -> Result<PathBuf> {
        let job = self.get(id)?;
        if job.kind != "export" || job.status != JobStatus::Ready {
            return Err(AppError::Conflict(format!("export `{id}` is not ready")));
        }
        Ok(exports_dir(home)?.join(format!("{id}.rdstate")))
    }

    /// Deletes an export's file once it was sent on.
    pub fn remove_export(&self, home: &Path, id: &str) -> Result<()> {
        let job = self.get(id)?;
        if job.kind != "export" {
            return Err(AppError::NotFound(format!("no export `{id}`")));
        }
        if job.status == JobStatus::Running {
            return Err(AppError::Conflict(format!(
                "export `{id}` is still running"
            )));
        }
        let _ = std::fs::remove_file(exports_dir(home)?.join(format!("{id}.rdstate")));
        self.lock().remove(id);
        Ok(())
    }

    /// Starts checking and staging the uploaded bundle at `bundle` (in `upload_dir`, removed
    /// after) for `home`, whose server runs on `database`; once staged, the server restarts to
    /// apply it.
    pub fn start_import(
        self: &Arc<Self>,
        (home, database): (PathBuf, PathBuf),
        mode: ImportMode,
        bundle: PathBuf,
        upload_dir: PathBuf,
        key: BundleKey,
        drain: crate::uploads::DrainGuard,
    ) -> Result<Job> {
        let job = match self.begin("import", "imp") {
            Ok(job) => job,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&upload_dir);
                drop(drain);
                return Err(error);
            }
        };
        let jobs = self.clone();
        let id = job.id.clone();
        tokio::spawn(async move {
            let target = ImportTarget {
                home: &home,
                database: &database,
                mode,
            };
            let result = super::stage_import(target, &bundle, key).await;
            let _ = tokio::fs::remove_dir_all(&upload_dir).await;
            drop(drain);
            let staged = result.is_ok();
            jobs.update(&id, |job| match result {
                Ok(staged) => {
                    job.status = JobStatus::Staged;
                    job.manifest = Some(staged.manifest);
                    job.notes = staged.notes;
                }
                Err(error) => {
                    job.status = JobStatus::Failed;
                    job.error = Some(error.to_string());
                }
            });
            if staged {
                tokio::time::sleep(RESTART_DELAY).await;
                tracing::info!("restarting to apply the imported state");
                crate::request_restart();
            }
        });
        Ok(job)
    }

    pub(crate) fn has_running_kind(&self, kind: &str) -> bool {
        self.lock()
            .values()
            .any(|job| job.kind == kind && job.status == JobStatus::Running)
    }

    /// Drops expired export bundles (and `.partial` remnants) when no export is currently running,
    /// and evicts `Ready` export jobs whose file was removed.
    pub(crate) fn sweep_stale_exports(&self, home: &Path) -> usize {
        if self.has_running_kind("export") {
            return 0;
        }
        let dir = home.join(super::DIR).join("exports");
        let removed = sweep_exports(&dir);
        if removed > 0 {
            self.lock().retain(|id, job| {
                !(job.kind == "export"
                    && job.status == JobStatus::Ready
                    && !dir.join(format!("{id}.rdstate")).exists())
            });
        }
        removed
    }
}

/// Drops exports nobody downloaded within a day.
fn sweep_exports(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let old = meta
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > EXPORT_TTL);
        if old && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
