//! The Space contract: what a Space module declares, and the core's ledger that installs,
//! upgrades and uninstalls it so the schema returns to what it was before.

use std::sync::Arc;

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;

mod ledger;

pub use ledger::{SpaceLedger, SpaceStatus};

/// Most query functions one Space may give Main; each one is sent on every Main request.
pub const MAX_MAIN_TOOLS: usize = 8;

/// One schema step a Space ships. Versions increase; a recorded one never changes.
#[derive(Debug, Clone, Copy)]
pub struct SpaceMigration {
    pub version: i64,
    pub description: &'static str,
    pub sql: &'static str,
}

/// A module that plugs into the core. The core never imports one; only a binary lists them.
pub trait Space: Send + Sync {
    /// Lowercase letters and digits, starting with a letter; every object it creates is named `<id>_…`.
    fn id(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn migrations(&self) -> &'static [SpaceMigration];
    /// Read-only functions Main may call while the Space is on, named `<id>_<name>`.
    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>>;
}

/// A read-only connection to the operator database, handed to a Space's query functions.
#[derive(Clone)]
pub struct SpaceReader {
    pool: SqlitePool,
}

impl SpaceReader {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The pool behind this handle; every connection in it is opened read-only.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

/// The tool source name under which a Space's functions are registered.
pub fn tool_source(id: &str) -> String {
    format!("{}{id}", rushdino_agent::tool_registry::SPACE_SOURCE_PREFIX)
}

pub(crate) fn validate_id(id: &str) -> Result<()> {
    let mut chars = id.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "space id `{id}` must be lowercase letters and digits starting with a letter"
        )))
    }
}

/// The functions `space` offers Main, refused whole when one breaks the naming or count rule.
pub fn checked_main_tools(space: &dyn Space, reader: SpaceReader) -> Result<Vec<Arc<dyn Tool>>> {
    let tools = space.main_tools(reader);
    if tools.len() > MAX_MAIN_TOOLS {
        return Err(AppError::Validation(format!(
            "space `{}` offers {} functions to Main; the limit is {MAX_MAIN_TOOLS}",
            space.id(),
            tools.len()
        )));
    }
    let prefix = format!("{}_", space.id());
    if let Some(tool) = tools.iter().find(|tool| !tool.name().starts_with(&prefix)) {
        return Err(AppError::Validation(format!(
            "space `{}` function `{}` must be named `{prefix}…`",
            space.id(),
            tool.name()
        )));
    }
    Ok(tools)
}
