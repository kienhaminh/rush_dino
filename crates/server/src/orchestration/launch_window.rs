//! The pilot-wide launch exclusion window. It is held from the pre-spawn checks until the
//! child's identity is durable, or until an outcome without a recorded identity is
//! persisted, never for the child's whole run. One-child-at-a-time stays enforced by the
//! durable unresolved-invocation checks in every admission transaction.
use std::sync::{Arc, Mutex};
use tokio::sync::OwnedMutexGuard;

#[derive(Clone)]
pub(super) struct LaunchWindow(Arc<Mutex<Option<OwnedMutexGuard<()>>>>);

impl LaunchWindow {
    pub(super) fn new(guard: OwnedMutexGuard<()>) -> Self {
        Self(Arc::new(Mutex::new(Some(guard))))
    }

    pub(super) async fn open(gate: &Arc<tokio::sync::Mutex<()>>) -> Self {
        Self::new(gate.clone().lock_owned().await)
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.lock().is_ok_and(|slot| slot.is_some())
    }

    /// Release the gate once the launched child's identity is durable.
    pub(super) fn close(&self) {
        let guard = self.0.lock().map(|mut slot| slot.take());
        drop(guard);
    }
}
