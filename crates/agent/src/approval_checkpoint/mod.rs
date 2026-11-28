mod frame;
mod merge;
mod store;

use std::{
    future::Future,
    sync::{Arc, Mutex},
};

use rushdino_common::Result;
use serde_json::Value;
use sqlx::SqlitePool;

pub use frame::{
    child_metadata, child_scope, current, ensure_child_metadata, note_completed, note_started,
    recorded_result, resume_tool, set_child_metadata, snapshot, update,
};
pub(crate) use frame::is_reread;
pub use merge::stamp_approvals;
pub(crate) use store::read_request;
pub use store::{ApprovalCheckpointStore, ClaimedApproval, OpenApproval};

tokio::task_local! {
    pub(super) static CHECKPOINT: Mutex<Value>;
    pub(super) static FRAME_PATH: Vec<String>;
    static CALL_KEY: String;
    pub(super) static CHECKPOINT_POOL: Arc<SqlitePool>;
}

pub const UNKNOWN_EFFECT: &str =
    "Outcome unknown. Couldn't confirm whether this finished. It was not run again.";

pub async fn scope<F: Future>(checkpoint: Value, future: F) -> F::Output {
    CHECKPOINT.scope(Mutex::new(checkpoint), future).await
}

pub fn bind_pool<F: Future>(pool: Arc<SqlitePool>, future: F) -> impl Future<Output = F::Output> {
    CHECKPOINT_POOL.scope(pool, Box::pin(future))
}

pub fn bound_pool() -> Option<Arc<SqlitePool>> {
    CHECKPOINT_POOL.try_with(Arc::clone).ok()
}

pub fn with_call_key<F: Future>(
    key: impl Into<String>,
    future: F,
) -> impl Future<Output = F::Output> {
    // Dispatch repeats at every delegation depth; keep the call body off its frame.
    CALL_KEY.scope(key.into(), Box::pin(future))
}

pub fn call_key() -> Option<String> {
    CALL_KEY.try_with(|key| key.clone()).ok()
}

pub(super) fn frame_path() -> Vec<String> {
    FRAME_PATH.try_with(|path| path.clone()).unwrap_or_default()
}

pub(super) fn with_root<T>(edit: impl FnOnce(&mut Value) -> T) -> Option<T> {
    CHECKPOINT
        .try_with(|value| {
            let mut guard = value.lock().expect("checkpoint lock poisoned");
            edit(&mut guard)
        })
        .ok()
}

pub async fn flush() -> Result<()> {
    let Some(root) = snapshot() else {
        return Ok(());
    };
    let Some(run_id) = root
        .get("run_id")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    let Ok(pool) = CHECKPOINT_POOL.try_with(Arc::clone) else {
        return Ok(());
    };
    ApprovalCheckpointStore::new(pool)
        .save_chain(&run_id, &root)
        .await
}

#[cfg(test)]
#[path = "approval_checkpoint_tests.rs"]
mod tests;
