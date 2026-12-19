//! Lifecycle hooks into Dreaming state tables from core agent operations.
use chrono::Utc;
use rushdino_common::Result;
use sqlx::SqlitePool;

pub fn target_scope_for_bot(bot_id: &str) -> String {
    if bot_id == crate::agent_manager::MAIN_BOT_SLUG {
        crate::agent_manager::MAIN_BOT_SLUG.to_owned()
    } else {
        format!("agent:{bot_id}")
    }
}

/// Marks active/staged SIM entries for `bot_id` as `stale_model` when its model changes so
/// the next Dreamer cycle re-verifies guidance under the new model.
pub async fn mark_bot_model_changed(
    pool: &SqlitePool,
    bot_id: &str,
    new_model: &str,
) -> Result<usize> {
    let target_scope = if bot_id == rushdino_common::bot_identity::main_id(pool).await? {
        "main".to_owned()
    } else {
        target_scope_for_bot(bot_id)
    };
    let now = Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let affected = sqlx::query(
        "UPDATE dream_sim_entries \
         SET status = 'stale_model', updated_at = ?3 \
         WHERE target_scope = ?1 \
           AND status IN ('applied', 'staged') \
           AND target_model <> ?2",
    )
    .bind(&target_scope)
    .bind(new_model)
    .bind(&now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    Ok(affected as usize)
}
