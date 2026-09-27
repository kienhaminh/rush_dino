//! A copy-on-write fork of a folder, the diff it accumulates against the
//! folder's base manifest, and a three-way apply of that diff to the folder.
mod apply;
mod capture;
mod fork;
mod scan;

pub use apply::{apply, preview, ApplyReport};
pub use capture::{capture, Change, ChangeKind, Diff, LineCounts};
pub use fork::{fork, remove, Fork};
pub use scan::{git_listed, measure, snapshot, Entry, EntryKind, Limits, Measured, Snapshot};

use rushdino_common::{AppError, RefusalKind, Result};

pub const CODE_WORKSPACE_TOO_LARGE: &str = "workspace_too_large";
pub const CODE_UNSUPPORTED_SNAPSHOT: &str = "unsupported_snapshot";

/// Runs a blocking fork, capture, apply or measure off the async runtime.
pub async fn blocking<T, F>(work: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Agent(format!("workspace task failed: {e}")))?
}

fn unsupported(message: String) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: CODE_UNSUPPORTED_SNAPSHOT,
        message,
    }
}
