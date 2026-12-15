use std::time::Duration;

use rushdino_common::Result;

use crate::{channels::remove_group_seats, runtime_state::RuntimeState};

use super::{client::MembershipCheck, fetch_connection_row, TelegramManager};

impl TelegramManager {
    pub(super) async fn reconcile_memberships(
        &self,
        runtime: &RuntimeState,
        agent_id: &str,
        start: usize,
    ) -> Result<usize> {
        let pool = runtime.pool();
        let chats: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT c.external_chat_id FROM channels c JOIN channel_seats s ON s.channel_id = c.id \
             WHERE c.platform = 'telegram' AND c.kind IN ('group', 'topic') AND s.bot_id = ?1 ORDER BY c.external_chat_id",
        )
        .bind(agent_id)
        .fetch_all(pool.as_ref())
        .await?;
        if chats.is_empty() {
            return Ok(0);
        }
        let Some(token) = self.get_bot_token(agent_id)? else {
            return Ok(0);
        };
        let Some(bot_id) = self.get_me(&token).await?.id else {
            return Ok(0);
        };
        let count = chats.len().min(50);
        let start = start % chats.len();
        let mut checked = 0;
        for i in 0..count {
            if i > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            let chat = &chats[(start + i) % chats.len()];
            checked += 1;
            let Ok(chat_id) = chat.parse::<i64>() else {
                continue;
            };
            let Some(connection) = fetch_connection_row(pool.as_ref(), agent_id).await? else {
                break;
            };
            if !connection.enabled
                || self.get_bot_token(agent_id)?.as_deref() != Some(token.as_str())
            {
                break;
            }
            let first = self.own_membership(&token, chat_id, bot_id).await;
            match first {
                MembershipCheck::Present | MembershipCheck::SkipChat => continue,
                MembershipCheck::Backoff => break,
                MembershipCheck::Absent | MembershipCheck::DeletedGroup => {}
            }
            let lock = self.poll_lock(agent_id).await;
            let _guard = lock.lock().await;
            let Some(connection) = fetch_connection_row(pool.as_ref(), agent_id).await? else {
                break;
            };
            if !connection.enabled
                || self.get_bot_token(agent_id)?.as_deref() != Some(token.as_str())
            {
                break;
            }
            // Serialize a fresh confirmation with update handling, rather than requiring
            // unrelated updates on this account to stop while the first request runs.
            let confirmed = tokio::time::timeout(
                Duration::from_secs(3),
                self.own_membership(&token, chat_id, bot_id),
            )
            .await;
            if self.get_bot_token(agent_id)?.as_deref() != Some(token.as_str()) {
                break;
            }
            match confirmed {
                Ok(result @ (MembershipCheck::Absent | MembershipCheck::DeletedGroup)) => {
                    let group_deleted = first == MembershipCheck::DeletedGroup
                        && result == MembershipCheck::DeletedGroup;
                    remove_group_seats(pool.as_ref(), chat, (!group_deleted).then_some(agent_id))
                        .await?;
                }
                Ok(MembershipCheck::Present | MembershipCheck::SkipChat) => {}
                Ok(MembershipCheck::Backoff) | Err(_) => break,
            }
        }
        Ok((start + checked) % chats.len())
    }
}
