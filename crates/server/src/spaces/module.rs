//! Unified `SpaceModule` contract for built-in Spaces (`build`, `research`, `design`, `office`).

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use rushdino_agent::{background_processes::BackgroundProcesses, AgentRuntime, Tool};
use sqlx::SqlitePool;

use super::{
    build::BuildStore, design::DesignStore, office::OfficeStore, research::ResearchStore,
};
use crate::agent_tools::{
    build::BuildSpaceTool, design::DesignSpaceTool, office::OfficeSpaceTool,
    research::ResearchSpaceTool,
};

/// Shared server dependencies injected into built-in Spaces when registered on a live engine.
#[derive(Clone)]
pub struct SpaceRuntimeCtx {
    pub pool: Arc<SqlitePool>,
    pub runtime: Arc<AgentRuntime>,
    pub background_processes: Arc<BackgroundProcesses>,
    pub data_dir: PathBuf,
}

/// Cohesive server-side capability unit for one built-in Space.
pub trait SpaceModule: Send + Sync {
    fn id(&self) -> &'static str;

    /// Operational tools owned by this Space while it is enabled (`ToolSource::Space(id)`).
    fn op_tools(&self, ctx: &SpaceRuntimeCtx) -> Vec<Arc<dyn Tool>>;
}

pub struct BuildSpaceModule;

impl SpaceModule for BuildSpaceModule {
    fn id(&self) -> &'static str {
        "build"
    }

    fn op_tools(&self, ctx: &SpaceRuntimeCtx) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(BuildSpaceTool::new(
            BuildStore::new(ctx.pool.clone()),
            ctx.runtime.clone(),
            ctx.background_processes.clone(),
        ))]
    }
}

pub struct ResearchSpaceModule;

impl SpaceModule for ResearchSpaceModule {
    fn id(&self) -> &'static str {
        "research"
    }

    fn op_tools(&self, ctx: &SpaceRuntimeCtx) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(ResearchSpaceTool::new(
            ResearchStore::new(ctx.pool.clone()),
            ctx.runtime.clone(),
            ctx.background_processes.clone(),
        ))]
    }
}

pub struct DesignSpaceModule;

impl SpaceModule for DesignSpaceModule {
    fn id(&self) -> &'static str {
        "design"
    }

    fn op_tools(&self, ctx: &SpaceRuntimeCtx) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(DesignSpaceTool::new(DesignStore::new(
            ctx.pool.clone(),
            ctx.data_dir.clone(),
        )))]
    }
}

pub struct OfficeSpaceModule;

impl SpaceModule for OfficeSpaceModule {
    fn id(&self) -> &'static str {
        "office"
    }

    fn op_tools(&self, ctx: &SpaceRuntimeCtx) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(OfficeSpaceTool::new(OfficeStore::new(
            ctx.pool.clone(),
        )))]
    }
}

pub(crate) fn builtin_modules() -> BTreeMap<String, Arc<dyn SpaceModule>> {
    let modules: [Arc<dyn SpaceModule>; 4] = [
        Arc::new(BuildSpaceModule),
        Arc::new(ResearchSpaceModule),
        Arc::new(DesignSpaceModule),
        Arc::new(OfficeSpaceModule),
    ];
    modules
        .into_iter()
        .map(|module| (module.id().to_owned(), module))
        .collect()
}
