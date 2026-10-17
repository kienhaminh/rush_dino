//! Telegram reactions to the bot's replies become feedback Observations (ADR 0035). The
//! paired or allowed owner speaks as `user`; any other member of an allowed group is
//! `third_party`. Reactions to other messages, anonymous ones and unauthorized chats are
//! dropped.
use std::sync::Arc;

use rushdino_agent::observations::{
    response_scope, Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
};
use rushdino_common::Result;
use sqlx::SqlitePool;

use super::{
    client::TelegramMessageReaction, pairing_storage, storage::REPLY_OF_UPDATE,
    valid_telegram_group_id, valid_telegram_user_id,
};

pub(super) struct ReactionContext<'a> {
    pub bot_id: i64,
    pub update_id: i64,
    pub allowed_user_ids: &'a [i64],
    pub allowed_group_ids: &'a [i64],
    pub fingerprint: &'a str,
}

pub(super) async fn record(
    pool: &Arc<SqlitePool>,
    context: ReactionContext<'_>,
    reaction: &TelegramMessageReaction,
) -> Result<()> {
    let Some(user) = reaction.user.as_ref().filter(|user| {
        !user.is_bot && user.id != context.bot_id && valid_telegram_user_id(user.id)
    }) else {
        return Ok(());
    };
    let chat = &reaction.chat;
    let private = match chat.kind.as_str() {
        "private" if chat.id == user.id => true,
        "group" | "supergroup"
            if valid_telegram_group_id(chat.id) && context.allowed_group_ids.contains(&chat.id) =>
        {
            false
        }
        _ => return Ok(()),
    };
    let owner = context.allowed_user_ids.contains(&user.id)
        || pairing_storage::is_paired_user(
            pool.as_ref(),
            context.fingerprint,
            context.bot_id,
            user.id,
        )
        .await?;
    if private && !owner {
        return Ok(());
    }
    let reply: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT u.conversation_id, u.run_id, \
               (SELECT m.id FROM telegram_updates u {REPLY_OF_UPDATE} \
                WHERE u.bot_id=o.bot_id AND u.update_id=o.update_id \
                ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1) \
             FROM telegram_outbox o \
             LEFT JOIN telegram_updates u ON u.bot_id=o.bot_id AND u.update_id=o.update_id \
             WHERE o.bot_id=?1 AND o.chat_id=?2 AND o.telegram_message_id=?3 AND o.state='sent' \
             ORDER BY o.sequence LIMIT 1"
    ))
    .bind(context.bot_id)
    .bind(chat.id)
    .bind(reaction.message_id)
    .fetch_optional(pool.as_ref())
    .await?;
    let Some((conversation_id, run_id, reply_id)) = reply else {
        return Ok(());
    };
    let project_id = match (&conversation_id, &reply_id) {
        (Some(conversation), Some(reply)) => {
            response_scope(pool.as_ref(), conversation, reply).await?
        }
        _ => None,
    };
    let emojis: Vec<&str> = reaction
        .new_reaction
        .iter()
        .filter(|reaction| reaction.kind == "emoji")
        .filter_map(|reaction| reaction.emoji.as_deref())
        .collect();
    let signal = if emojis.contains(&"👍") {
        "thumbs_up"
    } else if emojis.contains(&"👎") {
        "thumbs_down"
    } else if reaction.new_reaction.is_empty() {
        "reaction_cleared"
    } else {
        "emoji_reaction"
    };
    let speaker = if owner { "The user" } else { "A group member" };
    let content = if reaction.new_reaction.is_empty() {
        format!("{speaker} removed their reaction from a Telegram reply.")
    } else if emojis.is_empty() {
        format!("{speaker} reacted to a Telegram reply.")
    } else {
        format!(
            "{speaker} reacted {} to a Telegram reply.",
            emojis.join(" ")
        )
    };
    ObservationStore::new(pool.clone())
        .append(NewObservation {
            source_id: format!("telegram:{}:{}", context.bot_id, context.update_id),
            project_id,
            provenance: if owner {
                Provenance::User
            } else {
                Provenance::ThirdParty
            },
            kind: ObservationKind::Feedback,
            signal: Some(signal.to_owned()),
            content,
            evidence: Evidence {
                conversation_id,
                run_id,
                // The RushDino reply when its run is known, else Telegram's message.
                message_id: reply_id
                    .or_else(|| Some(format!("telegram:{}:{}", chat.id, reaction.message_id))),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(())
}
