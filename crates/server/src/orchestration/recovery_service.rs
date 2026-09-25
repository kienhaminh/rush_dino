//! Startup and continuing reconciliation share evidence inspection; reads never dispatch.
use super::{connections::error, OrchestrationService, PilotApiError};
use axum::http::StatusCode;
use rushdino_common::orchestration::{command_digest, parse_reconcile};
use serde_json::Value;
use std::{sync::Arc, time::Duration};

impl OrchestrationService {
    pub(super) async fn submit_reconcile(
        self: &Arc<Self>,
        owner: &str,
        work: &str,
        body: &[u8],
    ) -> Result<(StatusCode, Value), PilotApiError> {
        let request = parse_reconcile(body).map_err(|_| {
            PilotApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_work_command",
                "Expected a valid evidence-only reconcile command.",
            )
        })?;
        let digest = command_digest(&format!("reconcile:{work}"), &request)
            .map_err(|_| error("invalid_work_command"))?;
        self.require_work_authority()?;
        if request.schema_version != 1 {
            return Err(error("unsupported_schema_version"));
        }
        let response = self
            .store
            .request_reconciliation(owner, work, &request, &digest)
            .await?;
        // The durable receipt survives disconnects. Startup and the periodic worker
        // inspect unresolved state even if the notification is lost.
        self.recovery_notify.notify_one();
        let status = if response["replayed"] == true {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        };
        Ok((status, response))
    }

    /// One weakly held worker per server, so dropping the app releases dispatcher ownership.
    /// Each pass is serialized and bounded by the archive page and stop-adapter deadlines.
    pub(crate) fn start_recovery(self: &Arc<Self>) {
        if !self.execution_enabled {
            return;
        }
        let weak = Arc::downgrade(self);
        let notify = self.recovery_notify.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {},
                    _ = notify.notified() => {},
                }
                let Some(service) = weak.upgrade() else {
                    return;
                };
                if service.reconcile_evidence().await.is_err() {
                    tracing::error!(
                        "Pilot reconciliation deferred: evidence or persistence unavailable"
                    );
                }
                service.start_planning_dispatch();
                service.start_coding_dispatch();
            }
        });
    }

    pub(super) async fn reconcile_evidence(&self) -> Result<(), super::work_store::StoreError> {
        let _guard = self.recovery_gate.lock().await;
        self.fence_interrupted_policies().await?;
        self.recover_result_archives().await?;
        {
            let _window = super::launch_window::LaunchWindow::open(&self.launch_gate).await;
            for id in self.store.unfinished_intents().await? {
                if !self.owned(&id) {
                    self.store.mark_unowned_intent(&id).await?;
                }
            }
        }
        self.recover_cancellations().await?;
        self.store.expire_waiting_batch().await?;
        self.store.observe_interrupted_processes().await
    }
}
