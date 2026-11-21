//! The server's owner of the listed Spaces: applies the `[spaces]` switch and offers the
//! query functions of every Space that is on to Main's tool registry.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use rushdino_agent::{Tool, ToolRegistry};
use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_space::{checked_main_tools, tool_source, Space, SpaceLedger, SpaceReader};
use serde::Serialize;
use sqlx::SqlitePool;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SpaceView {
    pub id: String,
    pub description: String,
    pub installed: bool,
    pub enabled: bool,
}

pub struct SpaceHost {
    ledger: SpaceLedger,
    reader: SpaceReader,
    /// Main's functions of every Space that is on, by id.
    tools: RwLock<BTreeMap<String, Vec<Arc<dyn Tool>>>>,
}

impl SpaceHost {
    pub async fn new(
        pool: SqlitePool,
        db_path: &Path,
        spaces: Vec<Arc<dyn Space>>,
    ) -> Result<Self> {
        let ledger = SpaceLedger::new(pool, db_path, spaces).await?;
        let reader = ledger.reader().await?;
        Ok(Self {
            ledger,
            reader,
            tools: RwLock::new(BTreeMap::new()),
        })
    }

    /// Installs or upgrades each Space `enabled` lists and keeps the functions of those that are
    /// on. A Space that fails to install stays off; the others still apply.
    pub async fn apply(&self, enabled: &[String]) {
        let mut on = BTreeMap::new();
        for id in enabled {
            let Ok(space) = self.ledger.space(id) else {
                tracing::warn!(space = %id, "[spaces] enables a Space this build does not list");
                continue;
            };
            let tools = match self.ledger.install(id).await {
                Ok(()) => checked_main_tools(space.as_ref(), self.reader.clone()),
                Err(error) => Err(error),
            };
            match tools {
                Ok(tools) => {
                    on.insert(id.clone(), tools);
                }
                Err(error) => tracing::error!(space = %id, %error, "space stays off"),
            }
        }
        *self.tools.write().expect("space tools lock poisoned") = on;
    }

    /// Publishes the functions of the Spaces that are on and removes those of the rest.
    pub fn register_into(&self, registry: &ToolRegistry) {
        let tools = self.tools.read().expect("space tools lock poisoned");
        for space in self.ledger.spaces() {
            let source = tool_source(space.id());
            match tools.get(space.id()) {
                Some(on) => registry.set_external(&source, on.clone()),
                None => registry.remove_external(&source),
            }
        }
    }

    pub async fn status(&self) -> Result<Vec<SpaceView>> {
        let on = self
            .tools
            .read()
            .expect("space tools lock poisoned")
            .clone();
        Ok(self
            .ledger
            .status()
            .await?
            .into_iter()
            .map(|status| SpaceView {
                enabled: on.contains_key(&status.id),
                id: status.id,
                description: status.description,
                installed: status.installed,
            })
            .collect())
    }

    /// Drops everything the Space created. Refused while the Space is on.
    pub async fn uninstall(&self, id: &str) -> Result<PathBuf> {
        if self
            .tools
            .read()
            .expect("space tools lock poisoned")
            .contains_key(id)
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_enabled",
                message: format!("switch space `{id}` off in [spaces] before uninstalling it"),
            });
        }
        self.ledger.uninstall(id).await
    }
}

#[allow(dead_code)]
fn assert_send(host: &SpaceHost) {
    fn is_send<T: Send>(_: T) {}
    is_send(host.apply(&[]));
    is_send(host.uninstall(""));
    is_send(host.status());
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
