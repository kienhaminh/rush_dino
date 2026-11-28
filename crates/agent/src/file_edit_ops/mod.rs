//! The `read`, `edit` and `write` contract (ADR 0057): text decoding, exact-match
//! edits applied all or nothing, line-ending preservation, bounded unified diffs
//! and the stale-write check against what the session last read.

mod edits;
mod guards;
mod ops;
mod text;

#[cfg(test)]
use std::path::{Path, PathBuf};

#[cfg(test)]
use crate::file_state::FileStateStore;
#[cfg(test)]
use edits::{MAX_DIFF_BYTES, MAX_DIFF_LINES};

#[cfg(test)]
pub use edits::apply_edits;
#[allow(unused_imports)]
pub use edits::{prepare_write, unified_diff, Applied, Changed, Edit};
pub(crate) use guards::{check_core_file_size, protect_runtime_config};
#[allow(unused_imports)]
pub use guards::{is_credentials_file, is_protected_runtime_read, is_read_denied};
#[cfg(test)]
pub use ops::edit_file;
pub(crate) use ops::edit_file_in_home;
pub use ops::{read_file, write_file};
#[allow(unused_imports)]
pub use text::{LineEnding, TextFile};

#[cfg(test)]
#[path = "file_edit_ops_tests.rs"]
mod tests;
