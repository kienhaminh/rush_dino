//! Desktop client task payload used by `InputRequest.computer`.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClientTask {
    Capabilities,
    Read {
        path: String,
        offset: u64,
        limit: u64,
    },
    Codex {
        task: String,
        timeout_seconds: u64,
    },
}
