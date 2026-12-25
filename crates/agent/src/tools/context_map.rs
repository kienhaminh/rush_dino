use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};
use rushdino_context::{
    expand_node, inspect_nodes, search_context_map, AudienceKind, ExpandMode, ViewerScope,
};

use crate::{
    channel_turn,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContextMapAction {
    Inspect,
    Expand,
    Find,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContextMapExpandMode {
    Causes,
    Effects,
    Neighbors,
}

impl From<ContextMapExpandMode> for ExpandMode {
    fn from(value: ContextMapExpandMode) -> Self {
        match value {
            ContextMapExpandMode::Causes => Self::Causes,
            ContextMapExpandMode::Effects => Self::Effects,
            ContextMapExpandMode::Neighbors => Self::Neighbors,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContextMapArgs {
    /// Navigation action (`inspect`, `expand`, or `find`).
    pub action: ContextMapAction,
    /// Up to 5 canonical node IDs for `inspect`.
    pub ids: Option<Vec<String>>,
    /// Target canonical node ID for `expand`.
    pub id: Option<String>,
    /// Traversal direction for `expand` (`causes`, `effects`, or `neighbors`).
    pub mode: Option<ContextMapExpandMode>,
    /// Hop depth for `expand` (1 or 2, default 1).
    pub hops: Option<i64>,
    /// Search terms for `find`.
    pub query: Option<String>,
    /// Maximum result seeds for `find` (1..=20, default 8).
    pub limit: Option<i64>,
}

pub struct ContextMapTool {
    pool: Arc<SqlitePool>,
}

impl ContextMapTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }
}

fn audience_for_context(ctx: &ToolContext) -> AudienceKind {
    if channel_turn::channel_of_context(ctx).is_some()
        || ctx.telegram_card_dm_id.is_some()
        || !ctx.source_reads.outside().is_empty()
    {
        AudienceKind::Outside
    } else if ctx.turn == crate::caller::TurnAuthority::Background || ctx.delegation_depth > 0 {
        AudienceKind::Team
    } else if ctx.desktop_turn {
        AudienceKind::DesktopMain
    } else if ctx.internal_peer_assignment || ctx.group_task_receipt.is_some() {
        AudienceKind::Team
    } else {
        AudienceKind::Personal
    }
}

fn event_key_for_context(ctx: &ToolContext) -> Option<&str> {
    ctx.context_map_event_key
        .as_deref()
        .or(ctx.channel_receipt_id.as_deref())
        .or(ctx.group_task_receipt.as_deref())
        .or(ctx.conversation_id.as_deref())
}

/// Records passive `map_hit` / `map_miss` telemetry when an existing read tool opens a node
/// during a turn that has a frozen Context Map snapshot. Best-effort: never fails the caller.
pub(crate) async fn record_passive_read(pool: &SqlitePool, ctx: &ToolContext, node_id: &str) {
    let Some(event_key) = event_key_for_context(ctx) else {
        return;
    };
    let actor = ctx.actor_or_main();
    let audience = audience_for_context(ctx);
    let viewer = match ViewerScope::load_for_turn_with_conversation(
        pool,
        actor,
        audience,
        ctx.mission_id.as_deref(),
        ctx.conversation_id.as_deref(),
    )
    .await
    {
        Ok(v) => v,
        Err(error) => {
            tracing::debug!(%error, node_id, "passive context_map telemetry skipped (scope)");
            return;
        }
    };
    if let Err(error) =
        rushdino_context::record_map_access_telemetry(pool, event_key, actor, node_id, &viewer)
            .await
    {
        tracing::debug!(%error, node_id, "passive context_map telemetry skipped");
    }
}

#[async_trait]
impl TypedTool for ContextMapTool {
    type Args = ContextMapArgs;
    type Output = Value;
    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::CONTEXT_MAP;

    fn action_scope(&self, _args: &Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        channel_turn::channel_of_context(ctx).is_none() && ctx.telegram_card_dm_id.is_none()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        let audience = audience_for_context(ctx);
        let viewer = ViewerScope::load_for_turn_with_conversation(
            &self.pool,
            ctx.actor_or_main(),
            audience,
            ctx.mission_id.as_deref(),
            ctx.conversation_id.as_deref(),
        )
        .await?;
        let event_key = event_key_for_context(ctx);

        match args.action {
            ContextMapAction::Inspect => {
                let ids = args
                    .ids
                    .ok_or_else(|| AppError::Validation("ids is required for inspect".into()))?;
                let res = inspect_nodes(&self.pool, &ids, &viewer, event_key).await?;
                Ok(json!(res))
            }
            ContextMapAction::Expand => {
                let id = args
                    .id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("id is required for expand".into()))?;
                let mode = args.mode.map(Into::into).unwrap_or(ExpandMode::Neighbors);
                let hops = args.hops.unwrap_or(1).clamp(1, 2) as u8;
                let res = expand_node(&self.pool, id, mode, hops, &viewer, event_key).await?;
                Ok(json!(res))
            }
            ContextMapAction::Find => {
                let query = args
                    .query
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| AppError::Validation("query is required for find".into()))?;
                let limit = args.limit.map(|n| n.clamp(1, 20) as usize);
                let res = search_context_map(&self.pool, query, limit, &viewer, event_key).await?;
                Ok(json!(res))
            }
        }
    }
}

#[cfg(test)]
#[path = "context_map_tests.rs"]
mod tests;

#[cfg(test)]
mod audience_tests {
    use super::*;
    use crate::caller::TurnAuthority;

    #[test]
    fn outside_taint_background_and_delegation_restrict_context_map_audience() {
        let mut ctx = ToolContext {
            desktop_turn: true,
            ..Default::default()
        };
        assert_eq!(audience_for_context(&ctx), AudienceKind::DesktopMain);

        ctx.delegation_depth = 1;
        assert_eq!(audience_for_context(&ctx), AudienceKind::Team);

        ctx.delegation_depth = 0;
        ctx.turn = TurnAuthority::Background;
        assert_eq!(audience_for_context(&ctx), AudienceKind::Team);

        ctx.source_reads.record_outside("web_fetch");
        assert_eq!(audience_for_context(&ctx), AudienceKind::Outside);
    }
}
