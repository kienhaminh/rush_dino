//! File access checks, document extraction and paginated text reads.

mod guards;
mod ops;

pub use guards::{is_env_template_suffix, is_read_denied};
pub use ops::read_file;

#[cfg(test)]
#[path = "file_edit_ops_tests.rs"]
mod tests;
