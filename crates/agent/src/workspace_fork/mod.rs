//! A copy-on-write fork of a folder, the diff it accumulates against the
//! folder's base manifest, and a three-way apply of that diff to the folder.
mod apply;
mod capture;
mod fork;
mod scan;

pub use apply::{apply, ApplyReport};
pub use capture::{capture, Change, ChangeKind, Diff};
pub use fork::{fork, remove, Fork, ForkMethod};
pub use scan::{measure, snapshot, Entry, EntryKind, Limits, Measured, Snapshot};

use rushdino_common::{AppError, RefusalKind};

pub const CODE_WORKSPACE_TOO_LARGE: &str = "workspace_too_large";
pub const CODE_UNSUPPORTED_SNAPSHOT: &str = "unsupported_snapshot";

fn unsupported(message: String) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: CODE_UNSUPPORTED_SNAPSHOT,
        message,
    }
}
