//! Work-wide cancel. The fence and receipt commit inside the launch window before any
//! signal; a live owner stops its own child, and an unowned (post-restart) child is
//! signaled only after its recorded identity is verified.
use super::{
    connections::error,
    invocation::{self, StopSignal},
    launch_window::LaunchWindow,
    OrchestrationService, PilotApiError,
};
use axum::http::StatusCode;
use rushdino_common::orchestration::{command_digest, parse_cancel};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::watch;

/// Stop handle for a launch intent committed by this process.
pub(super) struct OwnedLaunch {
    work: String,
    stop: watch::Sender<bool>,
}

impl OrchestrationService {
    /// Register a committed intent while still inside the launch window, so cleanup
    /// never mistakes an in-process launch for an orphan.
    pub(super) fn register_launch(&self, invocation: &str, work: &str) -> StopSignal {
        let (stop, signal) = watch::channel(false);
        if let Ok(mut owned) = self.owned_launches.lock() {
            owned.insert(
                invocation.to_owned(),
                OwnedLaunch {
                    work: work.to_owned(),
                    stop,
                },
            );
        }
        signal
    }

    /// Forget a launch only after its outcome is persisted.
    pub(super) fn release_launch(&self, invocation: &str) {
        if let Ok(mut owned) = self.owned_launches.lock() {
            owned.remove(invocation);
        }
    }

    pub(super) fn owned(&self, invocation: &str) -> bool {
        self.owned_launches
            .lock()
            .map_or(true, |owned| owned.contains_key(invocation))
    }

    pub(super) async fn submit_cancel(
        self: &Arc<Self>,
        owner: &str,
        work: &str,
        body: &[u8],
    ) -> Result<(StatusCode, Value), PilotApiError> {
        let c = parse_cancel(body).map_err(|_| {
            PilotApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_work_command",
                "The cancel command envelope is invalid.",
            )
        })?;
        let digest = command_digest(&format!("cancel:{work}"), &c)
            .map_err(|_| error("invalid_work_command"))?;
        if let Some(v) = self
            .store
            .lookup_replay(owner, work, &c.command_id, &digest)
            .await?
        {
            // A receipt is not proof of termination: replay keeps cleanup going.
            self.continue_cleanup(owner, work);
            return Ok((StatusCode::OK, v));
        }
        self.require_work_authority()?;
        if c.schema_version != 1 {
            return Err(error("unsupported_schema_version"));
        }
        // Same exclusion as the spawn decision: either the fence is visible to the
        // pre-spawn check, or the child's identity is durable before the fence commits.
        let window = LaunchWindow::open(&self.launch_gate).await;
        let v = self
            .store
            .cancel_work(owner, work, &c.command_id, &digest)
            .await?;
        self.fault("crash-after-cancel-fence");
        drop(window);
        self.continue_cleanup(owner, work);
        let status = if v["replayed"] == true {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        };
        Ok((status, v))
    }

    /// Ask live owners to stop, then verify and stop any unowned launch in the background.
    fn continue_cleanup(self: &Arc<Self>, owner: &str, work: &str) {
        if !self.execution_enabled {
            return;
        }
        if let Ok(owned) = self.owned_launches.lock() {
            for launch in owned.values().filter(|launch| launch.work == work) {
                let _ = launch.stop.send(true);
            }
        }
        let service = self.clone();
        let (owner, work) = (owner.to_owned(), work.to_owned());
        tokio::spawn(async move {
            if service.cleanup_unowned(&owner, &work).await.is_err() {
                tracing::error!("Cancel cleanup persistence failed; the fence stays pending");
            }
        });
    }

    /// Stop launches of a fenced Work that no live owner will report on.
    pub(super) async fn cleanup_unowned(
        &self,
        owner: &str,
        work: &str,
    ) -> Result<(), super::work_store::StoreError> {
        let _cleanup = self.cleanup_gate.lock().await;
        let targets = {
            // Admission and registration share this window, so ownership is exact here.
            let _window = LaunchWindow::open(&self.launch_gate).await;
            let targets = self.store.cleanup_targets(owner, work).await?;
            targets
                .into_iter()
                .filter(|target| !self.owned(&target.invocation_id))
                .collect::<Vec<_>>()
        };
        for target in targets {
            let id = &target.invocation_id;
            let Some(pid) = target.pid else {
                // Intent without recorded identity: a child may exist and cannot be named.
                self.store
                    .record_cleanup_unknown(owner, work, id, "launch_window_unresolved")
                    .await?;
                continue;
            };
            match invocation::stop_recorded_group(pid, target.start_marker.as_deref()).await {
                Ok(()) => self.store.record_external_stop(id).await?,
                Err(code) => {
                    self.store
                        .record_cleanup_unknown(owner, work, id, code)
                        .await?
                }
            }
        }
        Ok(())
    }

    /// Startup: continue every pending fence, and fence Works whose interrupted launch
    /// lost its connection policy so they take the same verified cleanup path.
    pub(super) async fn fence_interrupted_policies(
        &self,
    ) -> Result<(), super::work_store::StoreError> {
        for (owner, work, connection, fingerprint) in self.store.interrupted_launches().await? {
            self.store.fence_expired(&owner, &work).await?;
            let snapshot = self.store.get_work(&owner, &work).await?;
            let unchanged = match self.connection(&connection) {
                Ok(profile) => super::connection_context::inspect(profile)
                    .await
                    .is_ok_and(|current| current.fingerprint == fingerprint),
                Err(_) => false,
            };
            let revoked = !unchanged
                || snapshot.is_none_or(|s| self.probe_policy(&s, &connection, None).is_err());
            if revoked {
                self.store.fence_revoked(&owner, &work).await?;
            }
        }
        Ok(())
    }

    pub(super) async fn recover_cancellations(&self) -> Result<(), super::work_store::StoreError> {
        self.fence_interrupted_policies().await?;
        for (owner, work) in self.store.pending_cancellations().await? {
            self.cleanup_unowned(&owner, &work).await?;
        }
        Ok(())
    }

    /// Test-mode directory for named barriers and faults; None in every real run.
    pub(super) fn barrier_dir(&self) -> Option<PathBuf> {
        self.pilot
            .as_ref()
            .filter(|pilot| pilot.test_mode)
            .and_then(|pilot| pilot.test_barrier_dir.clone())
    }

    /// Abort the process at a named point, simulating a crash after durable state.
    pub(super) fn fault(&self, name: &str) {
        if self
            .barrier_dir()
            .is_some_and(|dir| dir.join(name).exists())
        {
            std::process::abort();
        }
    }
}

/// Mark `name` reached and wait while its hold file exists (bounded).
pub(super) async fn barrier(dir: Option<&Path>, name: &str) {
    let Some(dir) = dir else { return };
    let _ = tokio::fs::write(dir.join(format!("{name}.reached")), b"reached").await;
    let hold = dir.join(format!("{name}.hold"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::fs::try_exists(&hold).await.unwrap_or(false)
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
