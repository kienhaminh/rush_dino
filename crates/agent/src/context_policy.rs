//! Operator-activated, revision-pinned policy. Scope identifiers come from turn admission.
use rushdino_common::{AppError, Result};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

struct Policy {
    rank: (bool, i64, i64),
    revision: String,
    text: String,
    conflict: bool,
}

/// Freeze applicable policies before the first model call. Replay reads the same decision.
pub async fn for_turn(
    pool: &SqlitePool,
    run_id: &str,
    bot_id: &str,
    conversation_id: &str,
    mission_id: Option<&str>,
) -> Result<String> {
    let mut tx = pool.begin().await?;
    let first = sqlx::query("INSERT OR IGNORE INTO context_policy_turns(event_id,bot_id,conversation_id,mission_id) VALUES (?,?,?,?)")
        .bind(run_id).bind(bot_id).bind(conversation_id).bind(mission_id).execute(&mut *tx).await?.rows_affected() == 1;
    if !first {
        let rendered = sqlx::query_scalar("SELECT rendered FROM context_policy_turns WHERE event_id=? AND bot_id=? AND conversation_id=? AND mission_id IS ?")
            .bind(run_id).bind(bot_id).bind(conversation_id).bind(mission_id).fetch_optional(&mut *tx).await?;
        return rendered.ok_or_else(|| {
            AppError::Conflict("policy snapshot belongs to another turn scope".into())
        });
    }
    sqlx::query(
        "INSERT INTO knowledge_turn_releases(event_id,space_id,release_id)
        SELECT DISTINCT ?1,f.space_id,a.release_id FROM space_files f
        LEFT JOIN knowledge_active_releases a ON a.space_id=f.space_id
        WHERE f.conversation_id=?2 OR f.mission_id=?3",
    )
    .bind(run_id)
    .bind(conversation_id)
    .bind(mission_id)
    .execute(&mut *tx)
    .await?;
    let channel = crate::channel_turn::channel_of_conversation(conversation_id);
    let connection: Option<String> = if crate::operator_chat::is_dm(bot_id, conversation_id) {
        let valid: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND source=? AND owner_id='local')").bind(conversation_id).bind(rushdino_common::models::TELEGRAM_DM_SOURCE).fetch_one(&mut *tx).await?;
        valid.then(|| {
            format!(
                "telegram:{}",
                conversation_id.split(':').nth(2).unwrap_or_default()
            )
        })
    } else if let Some(channel_id) = channel {
        sqlx::query_scalar("SELECT a.connection_id FROM context_channel_accounts a JOIN channel_messages m ON a.inbound_id=m.id WHERE m.channel_id=? AND a.recipient=? AND (EXISTS(SELECT 1 FROM channel_message_turns t WHERE t.inbound_id=a.inbound_id AND t.bot_id=a.recipient AND 'inbox:'||t.agent_message_id=?) OR EXISTS(SELECT 1 FROM channel_turn_runs r WHERE r.inbound_id=a.inbound_id AND r.run_id=?))").bind(channel_id).bind(bot_id).bind(run_id).bind(run_id).fetch_optional(&mut *tx).await?
    } else {
        None
    };
    let rows = sqlx::query(
        "SELECT p.*,k.content,
          CASE p.scope_kind WHEN 'all' THEN 0 WHEN 'connection' THEN 1 WHEN 'space' THEN 2 WHEN 'channel_group' THEN 2 WHEN 'mission' THEN 3 ELSE 4 END env_rank,
          CASE p.subject_kind WHEN 'team' THEN 0 WHEN 'room' THEN 1 ELSE 2 END subject_rank
         FROM context_policy_bindings p JOIN knowledge_revisions k USING(space_id,path,revision)
         WHERE p.revoked_at IS NULL AND EXISTS(SELECT 1 FROM spaces WHERE id=p.space_id)
          AND (p.subject_kind='team' OR (p.subject_kind='bot' AND p.subject_id=?1)
              OR (p.subject_kind='room' AND EXISTS(SELECT 1 FROM team_room_members WHERE room_id=p.subject_id AND bot_id=?1)))
          AND (p.scope_kind='all' OR (p.scope_kind='connection' AND p.scope_id=?5) OR (p.scope_kind='conversation' AND p.scope_id=?2)
              OR (p.scope_kind='mission' AND p.scope_id=?3)
              OR (p.scope_kind='space' AND EXISTS(SELECT 1 FROM space_files WHERE space_id=p.scope_id AND (conversation_id=?2 OR mission_id=?3)))
              OR (p.scope_kind='channel' AND p.scope_id=?4)
              OR (p.scope_kind='channel_group' AND EXISTS(SELECT 1 FROM channels c JOIN channels parent
                    ON c.platform=parent.platform AND c.external_chat_id=parent.external_chat_id
                    WHERE c.id=?4 AND parent.id=p.scope_id AND parent.external_thread_id='')) )
         ORDER BY topic, p.id")
        .bind(bot_id).bind(conversation_id).bind(mission_id).bind(channel).bind(connection).fetch_all(&mut *tx).await?;
    let mut topics = BTreeMap::<String, Policy>::new();
    for row in rows {
        let locked: bool = row.get("locked");
        let scope: i64 = row.get("env_rank");
        let subject: i64 = row.get("subject_rank");
        // A broader locked rule cannot be loosened by a narrower binding.
        let rank = if locked {
            (true, -scope, -subject)
        } else {
            (false, scope, subject)
        };
        let topic: String = row.get("topic");
        let revision: String = row.get("revision");
        if let Some(old) = topics.get_mut(&topic) {
            if old.rank == rank && old.revision != revision {
                old.conflict = true;
            }
            if old.rank >= rank {
                continue;
            }
        }
        let content: String = row.get("content");
        let id: String = row.get("id");
        let path: String = row.get("path");
        topics.insert(
            topic,
            Policy {
                rank,
                text: format!(
                    include_str!("../../catalog/prompts/chat/policy-binding.md"),
                    id = id,
                    path = path,
                    revision = revision,
                    content = content
                ),
                revision,
                conflict: false,
            },
        );
    }
    let mut rendered = String::new();
    for (topic, rule) in topics {
        if rule.conflict {
            return Err(AppError::Conflict(format!(
                "Operator review required for conflicting policies on {topic}"
            )));
        }
        if rendered.is_empty() {
            rendered.push_str(concat!(
                "\n\n",
                include_str!("../../catalog/prompts/chat/policies.md"),
                "\n"
            ));
        }
        rendered.push_str(&rule.text);
        rendered.push('\n');
    }
    if rendered.len() > 48 * 1024 {
        return Err(AppError::Validation(
            "Applicable policies exceed the turn budget; operator review required".into(),
        ));
    }
    sqlx::query("UPDATE context_policy_turns SET rendered=? WHERE event_id=?")
        .bind(&rendered)
        .bind(run_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(rendered)
}
