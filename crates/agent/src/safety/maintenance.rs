//! Shared admission lock for irreversible starts during managed updates.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rushdino_common::{AppError, Result};
use tokio::sync::Mutex;

#[derive(Default)]
pub struct MaintenanceAdmission {
    admission: Mutex<()>,
    maintenance: AtomicBool,
    generation: AtomicU64,
}

impl MaintenanceAdmission {
    /// Serializes an irreversible start with closing update admission.
    pub async fn admit<T>(&self, start: impl FnOnce() -> Result<T>) -> Result<T> {
        let _admission = self.admission.lock().await;
        if self.maintenance() {
            return Err(AppError::Conflict(
                "server is preparing for an update".to_owned(),
            ));
        }
        start()
    }

    pub async fn admit_async<T, F>(&self, start: impl FnOnce() -> F) -> Result<T>
    where
        F: std::future::Future<Output = Result<T>>,
    {
        let _admission = self.admission.lock().await;
        if self.maintenance() {
            return Err(AppError::Conflict(
                "server is preparing for an update".to_owned(),
            ));
        }
        start().await
    }

    /// Closes admission without cancelling work already running.
    pub async fn set_maintenance(&self, maintenance: bool) {
        let _admission = self.admission.lock().await;
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.maintenance.store(maintenance, Ordering::Release);
    }

    /// Starts a lease and returns its generation for conditional release.
    pub async fn begin_maintenance(&self) -> u64 {
        let _admission = self.admission.lock().await;
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.maintenance.store(true, Ordering::Release);
        generation
    }

    /// An expired lease cannot reopen admission after a newer update request.
    pub async fn release_maintenance(&self, generation: u64) -> bool {
        let _admission = self.admission.lock().await;
        if self.generation.load(Ordering::Acquire) != generation {
            return false;
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.maintenance.store(false, Ordering::Release);
        true
    }

    pub fn maintenance(&self) -> bool {
        self.maintenance.load(Ordering::Acquire)
    }
}

#[cfg(test)]
#[path = "maintenance_tests.rs"]
mod tests;
