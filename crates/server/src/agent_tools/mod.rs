//! In-process backend tools that depend on server-owned modules (`SpaceHost`, Space domain
//! services, and `LocalCliProbe`), injected into `AgentEngine` without looping back over HTTP.

use std::{path::PathBuf, sync::Arc};

use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

use rushdino_agent::{tool_registry::Tool, AgentRuntime};
use rushdino_common::{config::Provider, AppError, Result};

use crate::spaces::SpaceHost;

pub mod build;
pub mod capabilities;
pub mod design;
pub mod office;
pub mod research;
pub mod spaces;

/// Shared server dependencies used to build operational tools for enabled Spaces.
#[derive(Clone)]
pub struct SpaceOpToolContext {
    pub pool: Arc<SqlitePool>,
    pub runtime: Arc<AgentRuntime>,
    pub background_processes: Arc<rushdino_agent::background_processes::BackgroundProcesses>,
    pub data_dir: PathBuf,
}

/// Core backend tools always exposed to Main and teammates regardless of enabled Spaces.
pub fn build_core_backend_tools(
    spaces: Option<Arc<SpaceHost>>,
    config_path: PathBuf,
    credentials_path: PathBuf,
    effective_profile_id: Option<String>,
    effective_provider_kind: Option<Provider>,
) -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(spaces::ListSpacesTool::new(spaces)),
        Arc::new(capabilities::CapabilitiesTool::new(
            config_path,
            credentials_path,
            effective_profile_id,
            effective_provider_kind,
        )),
    ]
}

/// Builds the operational tool(s) owned by `space_id` when that Space is enabled.
pub fn build_space_op_tools_for(space_id: &str, ctx: &SpaceOpToolContext) -> Vec<Arc<dyn Tool>> {
    match space_id {
        "build" => vec![Arc::new(build::BuildSpaceTool::new(
            ctx.pool.clone(),
            ctx.runtime.clone(),
            ctx.background_processes.clone(),
        ))],
        "research" => vec![Arc::new(research::ResearchSpaceTool::new(
            ctx.pool.clone(),
            ctx.runtime.clone(),
        ))],
        "office" => vec![Arc::new(office::OfficeSpaceTool::new(ctx.pool.clone()))],
        "design" => vec![Arc::new(design::DesignSpaceTool::new(
            ctx.pool.clone(),
            ctx.data_dir.clone(),
        ))],
        _ => Vec::new(),
    }
}

pub(crate) fn required_str(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

pub(crate) fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

pub(crate) fn to_pretty_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string_pretty(value).map_err(|e| AppError::Agent(e.to_string()))
}
