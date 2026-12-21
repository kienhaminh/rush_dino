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
pub use edits::Edit;
#[cfg(test)]
use edits::{prepare_write, unified_diff};
pub(crate) use guards::{check_unrestricted_write_allowed, protect_runtime_config};
pub use guards::{is_env_template_suffix, is_read_denied};
pub use ops::{edit_file, read_file, write_file};
#[cfg(test)]
use text::{LineEnding, TextFile};

#[cfg(test)]
#[path = "file_edit_ops_tests.rs"]
mod tests;
