//! Source boundaries for operator instructions saved to a single bot.
use rushdino_common::Result;
use sqlx::SqliteConnection;

/// Inbox log IDs wrap the agent-message receipt ID; Main uses the message ID directly.
pub(super) async fn private_source(db: &mut SqliteConnection, message: &str) -> Result<bool> {
    let receipt = message.strip_prefix("inbox-user:").unwrap_or(message);
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM private_instruction_sources WHERE message_id=?1)",
    )
    .bind(receipt)
    .fetch_one(db)
    .await?)
}
