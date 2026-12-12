//! In-process discovery tool reporting installed Layer B local CLIs and active Layer A providers.

use std::path::PathBuf;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use rushdino_agent::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{config::Provider, AppError, Result};

use crate::capabilities_service::build_capabilities_response;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapabilitiesArgs {}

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
impl TypedTool for CapabilitiesTool {
    type Args = CapabilitiesArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "capabilities"
    }

    fn description(&self) -> &str {
        "Report coding agent CLIs installed on the server (`codex`, `claude`, `agy`, `opencode`) \
         and configured RushDino provider transport layers before external CLI delegation."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("capabilities", ToolCategory::Registered)
            .with_concurrency_safe(true)
    }

    async fn call(&self, _ctx: &ToolContext, _args: Self::Args) -> Result<Self::Output> {
        let report = build_capabilities_response(
            &self.config_path,
            &self.credentials_path,
            self.effective_profile_id.as_deref(),
            self.effective_provider_kind.as_ref(),
        )?;
        // The same report the HTTP API serializes in camelCase.
        serde_json::to_value(report)
            .map(snake_case_keys)
            .map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
