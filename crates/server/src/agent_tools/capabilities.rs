//! In-process discovery tool reporting installed Layer B local CLIs and active Layer A providers.

use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{config::Provider, Result};

use super::to_pretty_json;
use crate::capabilities_service::build_capabilities_response;

pub struct CapabilitiesTool {
    config_path: PathBuf,
    credentials_path: PathBuf,
    effective_profile_id: Option<String>,
    effective_provider_kind: Option<Provider>,
}

impl CapabilitiesTool {
    pub fn new(
        config_path: PathBuf,
        credentials_path: PathBuf,
        effective_profile_id: Option<String>,
        effective_provider_kind: Option<Provider>,
    ) -> Self {
        Self {
            config_path,
            credentials_path,
            effective_profile_id,
            effective_provider_kind,
        }
    }
}

#[async_trait]
impl Tool for CapabilitiesTool {
    fn name(&self) -> &str {
        "capabilities"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Report installed local CLIs (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) \
         and configured RushDino provider transport layers before external CLI delegation."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value) -> Result<String> {
        let report = build_capabilities_response(
            &self.config_path,
            &self.credentials_path,
            self.effective_profile_id.as_deref(),
            self.effective_provider_kind.as_ref(),
        )?;
        to_pretty_json(&report)
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
