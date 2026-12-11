//! Connector tool pins: what each connector's tools looked like when the server last listed
//! them, kept across restarts. A tool whose description, input schema or read-only hint changes
//! after a connector's first listing (or a tool that appears then) could be steering bots in a
//! new direction, so the change goes to the security log and the connector shows it until the
//! operator marks it reviewed. Bots keep the tools meanwhile.
use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;
use rushdino_common::{
    security_log::{self, ActorKind, NewEvent},
    Result,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use super::client::McpDiscoveredTool;

/// The most tool names one security log event lists per kind of change.
const LISTED: usize = 50;

#[derive(Clone)]
pub(crate) struct ToolPins {
    pool: Arc<SqlitePool>,
}

impl ToolPins {
    pub(crate) fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    /// Compares `tools` with the pins of `server`, records what changed and pins `tools`.
    /// Returns the tools still waiting to be reviewed.
    pub(crate) async fn check(
        &self,
        server: &str,
        tools: &[McpDiscoveredTool],
    ) -> Result<Vec<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let pinned: BTreeMap<String, (String, Option<String>)> =
            sqlx::query_as::<_, (String, String, Option<String>)>(
                "SELECT tool, fingerprint, changed_at FROM mcp_tool_pins WHERE server = ?",
            )
            .bind(server)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|(tool, fingerprint, changed_at)| (tool, (fingerprint, changed_at)))
            .collect();
        let first_listing = pinned.is_empty();
        let now = Utc::now().to_rfc3339();
        let current: BTreeMap<&str, String> = tools
            .iter()
            .map(|tool| (tool.name.as_str(), fingerprint(tool)))
            .collect();
        let (mut added, mut changed) = (Vec::new(), Vec::new());
        for (name, print) in &current {
            let mark = match pinned.get(*name) {
                Some((old, _)) if old == print => continue,
                Some(_) => {
                    changed.push(name.to_string());
                    Some(now.as_str())
                }
                None if first_listing => None,
                None => {
                    added.push(name.to_string());
                    Some(now.as_str())
                }
            };
            sqlx::query(
                "INSERT INTO mcp_tool_pins (server, tool, fingerprint, pinned_at, changed_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (server, tool) DO UPDATE SET fingerprint = excluded.fingerprint, \
                 pinned_at = excluded.pinned_at, changed_at = excluded.changed_at",
            )
            .bind(server)
            .bind(name)
            .bind(print)
            .bind(&now)
            .bind(mark)
            .execute(&mut *tx)
            .await?;
        }
        let removed: Vec<String> = pinned
            .keys()
            .filter(|name| !current.contains_key(name.as_str()))
            .cloned()
            .collect();
        for name in &removed {
            sqlx::query("DELETE FROM mcp_tool_pins WHERE server = ? AND tool = ?")
                .bind(server)
                .bind(name)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        if first_listing && !tools.is_empty() {
            self.log(
                server,
                "connector_tools_pinned",
                json!({ "tools": tools.len() }),
            )
            .await;
        } else if !(added.is_empty() && changed.is_empty() && removed.is_empty()) {
            self.log(
                server,
                "connector_tools_changed",
                json!({
                    "added": listed(&added),
                    "changed": listed(&changed),
                    "removed": listed(&removed),
                    "counts": { "added": added.len(), "changed": changed.len(), "removed": removed.len() },
                }),
            )
            .await;
        }
        self.unreviewed(server).await
    }

    /// The tools of `server` that appeared or changed since the operator last reviewed them.
    pub(crate) async fn unreviewed(&self, server: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT tool FROM mcp_tool_pins WHERE server = ? AND changed_at IS NOT NULL \
             ORDER BY tool",
        )
        .bind(server)
        .fetch_all(self.pool.as_ref())
        .await?)
    }

    /// The operator has looked at the changed tools of `server`.
    pub(crate) async fn mark_reviewed(&self, server: &str) -> Result<()> {
        let tools = self.unreviewed(server).await?;
        sqlx::query("UPDATE mcp_tool_pins SET changed_at = NULL WHERE server = ?")
            .bind(server)
            .execute(self.pool.as_ref())
            .await?;
        if !tools.is_empty() {
            security_log::record_or_warn(
                self.pool.as_ref(),
                NewEvent {
                    actor_kind: ActorKind::Operator,
                    actor_id: String::new(),
                    kind: "connector_tools_reviewed".to_owned(),
                    subject: server.to_owned(),
                    detail: json!({ "tools": listed(&tools) }),
                },
            )
            .await;
        }
        Ok(())
    }

    /// Forgets a connector that was removed, so one added later under its name starts afresh.
    pub(crate) async fn forget(&self, server: &str) -> Result<()> {
        sqlx::query("DELETE FROM mcp_tool_pins WHERE server = ?")
            .bind(server)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }

    async fn log(&self, server: &str, kind: &str, detail: Value) {
        security_log::record_or_warn(self.pool.as_ref(), NewEvent::system(kind, server, detail))
            .await;
    }
}

/// A tool's name, description, input schema (keys in a fixed order) and read-only hint.
pub(super) fn fingerprint(tool: &McpDiscoveredTool) -> String {
    let mut hasher = Sha256::new();
    for part in [
        tool.name.as_str(),
        tool.description.as_str(),
        &canonical(&tool.parameters),
        if tool.read_only { "read_only" } else { "" },
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hex::encode(&hasher.finalize()[..16])
}

/// `value` as JSON text with every object's keys sorted.
fn canonical(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let ordered: BTreeMap<&String, Value> = map
                    .iter()
                    .map(|(key, value)| (key, sorted(value)))
                    .collect();
                Value::Object(
                    ordered
                        .into_iter()
                        .map(|(key, value)| (key.clone(), value))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    // A map that keeps insertion order serializes in the order `sorted` inserted.
    sorted(value).to_string()
}

fn listed(names: &[String]) -> &[String] {
    &names[..names.len().min(LISTED)]
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
