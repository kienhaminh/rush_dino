use rushdino_common::{AppError, Result};
use sqlx::Row;

use super::AgentEngine;
use crate::{
    background_scope::BackgroundKind, runtime::RunSnapshot, tool_registry::SessionToolContext,
};

impl AgentEngine {
    pub(crate) fn background_tooling(&self, kind: BackgroundKind) -> SessionToolContext {
        kind.tooling(&self.session_ctx)
    }

    /// The kind of a general background session; `None` for any other
    /// conversation. A background session with
    /// no valid kind is an error, never a wider tool scope.
    pub(crate) async fn background_kind(
        &self,
        conversation_id: &str,
    ) -> Result<Option<BackgroundKind>> {
        let Some(row) = sqlx::query("SELECT source, background_kind FROM conversations WHERE id=?")
            .bind(conversation_id)
            .fetch_optional(self.pool.as_ref())
            .await?
        else {
            return Ok(None);
        };
        if row.try_get::<String, _>("source")? != "background" {
            return Ok(None);
        }
        let kind: Option<String> = row.try_get("background_kind")?;
        match kind {
            Some(kind) => BackgroundKind::parse(&kind).map(Some),
            None => Err(AppError::Validation(
                "Background session has no action kind".into(),
            )),
        }
    }

    pub async fn list_background_actions(&self, limit: i64) -> Result<Vec<RunSnapshot>> {
        list_background_actions_in(self.pool.as_ref(), self.runtime.as_ref(), limit).await
    }
}

pub async fn list_background_actions_in(
    pool: &sqlx::SqlitePool,
    _runtime: &crate::runtime::AgentRuntime,
    limit: i64,
) -> Result<Vec<RunSnapshot>> {
    let rows = sqlx::query(
        "SELECT \
           r.id, r.kind, r.state, r.source, r.session_id, r.conversation_id, r.title, r.input_text, \
           r.output_text, r.provider, r.model, r.fallback_profile_id, r.queue_position, r.active_tool, \
           r.policy_decision, r.approval_state, r.sandbox_state, r.effective_scope, r.reason, r.error, \
           r.selected_skills_json, \
           r.abort_requested, r.trace_id, r.parent_session_id, r.parent_run_id, r.created_at, \
           r.started_at, r.completed_at, r.updated_at, r.summary, r.plan_json, \
           CASE WHEN r.parent_session_id = ?2 THEN 'Desktop Chat' ELSE pc.title END AS parent_title \
         FROM runtime_runs r \
         LEFT JOIN conversations c ON c.id = r.session_id \
         LEFT JOIN conversations pc ON pc.id = r.parent_session_id \
         WHERE (c.owner_id='local' AND c.kind='user' AND c.source='background') \
            OR r.parent_session_id IS NOT NULL \
            OR c.parent_id IS NOT NULL \
            OR r.source LIKE 'tool:%' \
         ORDER BY r.created_at DESC, r.id DESC \
         LIMIT ?1",
    )
    .bind(limit.clamp(1, 200))
    .bind(rushdino_common::models::DESKTOP_CONVERSATION_ID)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(crate::runtime::store::map_run_row)
        .collect()
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;
