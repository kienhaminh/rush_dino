use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

use rushdino_common::orchestration::{FixtureModel, ProbeReply, ProbeTask};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;

pub(super) const MAX_CAPTURE_BYTES: usize = 64 * 1024;
const MAX_INPUT_BYTES: usize = 64 * 1024;

pub(super) fn make_input(task: &ProbeTask, requested_model: Option<&str>) -> Option<Vec<u8>> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ProbeInput<'a> {
        task: &'a ProbeTask,
        requested_model: Option<&'a str>,
    }
    if requested_model.is_some_and(|model| model.len() > 512) {
        return None;
    }
    let bytes = serde_json::to_vec(&ProbeInput {
        task,
        requested_model,
    })
    .ok()?;
    (bytes.len() <= MAX_INPUT_BYTES).then_some(bytes)
}

pub(super) fn model_matches(reply: &ProbeReply, requested: &str) -> bool {
    match reply.effective_model {
        Some(FixtureModel::Fixture) => requested == "fixture-model",
        None => false,
    }
}

#[derive(Default)]
pub(super) struct CapturedBytes {
    pub(super) bytes: Vec<u8>,
}

pub(super) async fn read_bounded<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
    total: Arc<AtomicUsize>,
    exceeded: Arc<AtomicBool>,
    retain: bool,
) -> std::io::Result<CapturedBytes> {
    let mut captured = CapturedBytes::default();
    let mut chunk = [0; 8192];
    loop {
        let count = reader.read(&mut chunk).await?;
        if count == 0 {
            return Ok(captured);
        }
        let prior = total
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                Some(current.saturating_add(count))
            })
            .unwrap_or_else(|current| current);
        let allowed = limit.saturating_sub(prior).min(count);
        if allowed < count {
            exceeded.store(true, Ordering::Relaxed);
        }
        if retain && allowed > 0 {
            captured.bytes.extend_from_slice(&chunk[..allowed]);
        }
    }
}

pub(super) async fn abort_and_join(
    stdin: JoinHandle<std::io::Result<()>>,
    stdout: JoinHandle<std::io::Result<CapturedBytes>>,
    stderr: JoinHandle<std::io::Result<CapturedBytes>>,
) {
    // The interrupted join may already have consumed a completed handle.
    // Only unfinished tasks need cancellation; never poll a consumed handle again.
    async fn abort_unfinished<T>(task: JoinHandle<T>) {
        if !task.is_finished() {
            task.abort();
            let _ = task.await;
        }
    }
    tokio::join!(
        abort_unfinished(stdin),
        abort_unfinished(stdout),
        abort_unfinished(stderr)
    );
}
