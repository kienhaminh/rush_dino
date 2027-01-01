//! Pluggable credential persistence boundary for OAuth tokens.
pub mod contract;
pub mod file;

pub use contract::{CacheStamp, CasOutcome, CredentialStore, StoredTokens};
pub use file::FileCredentialStore;
