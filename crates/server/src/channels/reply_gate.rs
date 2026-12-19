//! Jev-backed ambient reply gate for external group/topic channels.
//!
//! Decides whether a seated bot should respond to an ambient message using the
//! channel's dialogue, standing instructions, active agreements (charter, rules,
//! self-rules, context policies), and relevant knowledge (mission, skills, seat
//! notes, shared guidance, portable lessons, and channel tasks). Fails open
//! (`Reply`) on Jev errors or timeouts.

use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use rushdino_agent::{
    jev::{ChannelReplyScores, JevClient},
    memory::{derived_records, experience},
    AgentManager, AgentTemplate,
};

use super::{
    records::{ChannelRow, SeatAccount},
    InboundMessage,
};

const GATE_TIMEOUT: Duration = Duration::from_secs(3);
const NEEDS_RESPONSE_THRESHOLD: f64 = 0.50;
const AGREEMENTS_THRESHOLD: f64 = 0.50;
const KNOWLEDGE_THRESHOLD: f64 = 0.50;
const BETTER_TEAMMATE_THRESHOLD: f64 = 0.65;
const RECENT_MESSAGE_LIMIT: i64 = 12;
const MEMORY_ITEM_LIMIT: i64 = 15;
const TASKS_PER_BOT_LIMIT: usize = 5;
const POLICIES_LIMIT: usize = 8;
const KNOWLEDGE_LIMIT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GateDecision {
    Reply,
    Skip,
}

impl GateDecision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Reply => "reply",
            Self::Skip => "skip",
        }
    }
}

/// Evaluates raw Jev probabilities into a deterministic reply/skip decision.
pub(super) fn decide(scores: &ChannelReplyScores) -> GateDecision {
    let needs_reply = scores.needs_bot_response >= NEEDS_RESPONSE_THRESHOLD;
    let allowed = scores.allowed_by_agreements >= AGREEMENTS_THRESHOLD;
    let knowledgeable = scores.has_relevant_knowledge >= KNOWLEDGE_THRESHOLD;
    let teammate_better = scores
        .teammate_better_suited
        .is_some_and(|prob| prob >= BETTER_TEAMMATE_THRESHOLD);
    if needs_reply && allowed && knowledgeable && !teammate_better {
        GateDecision::Reply
    } else {
        GateDecision::Skip
    }
}

fn clip(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let clipped: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

fn opt_clip(text: Option<&str>, max_chars: usize) -> Value {
    match text.map(str::trim).filter(|s| !s.is_empty()) {
        Some(value) => Value::String(clip(value, max_chars)),
        None => Value::Null,
    }
}

fn bot_template(agent_manager: &AgentManager, bot_id: &str) -> Option<AgentTemplate> {
    if agent_manager.is_main(bot_id) {
        Some(agent_manager.get_main())
    } else {
        agent_manager.get(bot_id)
    }
}

struct BotSelfExtra<'a> {
    self_rules: Value,
    seat_notes: Value,
    policies: &'a [Value],
    relevant_knowledge: &'a [Value],
}

fn bot_profile_json(
    seat: &SeatAccount,
    template: Option<&AgentTemplate>,
    tasks: &[Value],
    extra: Option<BotSelfExtra<'_>>,
) -> Value {
    let mission = opt_clip(template.map(|t| t.description.as_str()), 600);
    let claim_tags = opt_clip(template.and_then(|t| t.claim_tags.as_deref()), 300);
    let skills = opt_clip(template.and_then(|t| t.skills.as_deref()), 300);
    let mut obj = json!({
        "name": clip(&seat.bot_name, 120),
        "slug": clip(&seat.slug, 80),
        "username": seat.username.as_deref().map(|u| clip(u, 80)),
        "seat_role": seat.role,
        "mission": mission,
        "claim_tags": claim_tags,
        "skills": skills,
        "channel_tasks": tasks,
    });
    if let (Some(extra), Some(map)) = (extra, obj.as_object_mut()) {
        map.insert(
            "charter".to_owned(),
            opt_clip(template.map(|t| t.system_prompt.as_str()), 700),
        );
        map.insert(
            "rules".to_owned(),
            opt_clip(template.and_then(|t| t.rules.as_deref()), 500),
        );
        map.insert("self_rules".to_owned(), extra.self_rules);
        map.insert("seat_notes".to_owned(), extra.seat_notes);
        map.insert("policies".to_owned(), json!(extra.policies));
        map.insert(
            "relevant_knowledge".to_owned(),
            json!(extra.relevant_knowledge),
        );
    }
    obj
}

fn resolve_speaker(
    direction: &str,
    sender_name: &str,
    bot_id: Option<&str>,
    bot_name: Option<&str>,
    chosen_bot_id: &str,
) -> (String, &'static str, bool) {
    if direction == "out" {
        let name = bot_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(bot_id)
            .unwrap_or("Bot");
        let is_this_bot = bot_id == Some(chosen_bot_id);
        (clip(name, 120), "bot", is_this_bot)
    } else {
        (clip(sender_name, 120), "human", false)
    }
}

async fn load_channel_memory(
    pool: &SqlitePool,
    channel_id: &str,
) -> rushdino_common::Result<(Option<String>, Vec<String>, Vec<Value>)> {
    let headline: Option<String> =
        sqlx::query_scalar("SELECT headline FROM channels WHERE id = ?1")
            .bind(channel_id)
            .fetch_optional(pool)
            .await?;
    let mut rows = sqlx::query(
        "SELECT kind, text FROM channel_memory_items \
         WHERE channel_id = ?1 ORDER BY rowid DESC LIMIT ?2",
    )
    .bind(channel_id)
    .bind(MEMORY_ITEM_LIMIT)
    .fetch_all(pool)
    .await?;
    rows.reverse();
    let mut standing_instructions = Vec::new();
    let mut items = Vec::new();
    for row in rows {
        let kind: String = row.get("kind");
        let text: String = row.get("text");
        if kind == "instruction" {
            standing_instructions.push(clip(&text, 240));
        } else {
            items.push(json!({
                "kind": kind,
                "text": clip(&text, 240),
            }));
        }
    }
    Ok((
        headline.map(|h| clip(&h, 200)).filter(|h| !h.is_empty()),
        standing_instructions,
        items,
    ))
}

async fn load_bot_self_context(
    pool: &SqlitePool,
    bot_id: &str,
) -> rushdino_common::Result<(Value, Value)> {
    let self_rules: Option<String> =
        sqlx::query_scalar("SELECT text FROM bot_self_rules WHERE bot_id = ?1")
            .bind(bot_id)
            .fetch_optional(pool)
            .await?;
    let seat_notes: Option<String> = sqlx::query_scalar(
        "SELECT text FROM bot_seat_notes WHERE bot_id = ?1 ORDER BY version DESC LIMIT 1",
    )
    .bind(bot_id)
    .fetch_optional(pool)
    .await?;
    Ok((
        opt_clip(self_rules.as_deref(), 600),
        opt_clip(seat_notes.as_deref(), 600),
    ))
}

async fn load_active_policies(
    pool: &SqlitePool,
    bot_id: &str,
    channel_id: &str,
    connection_id: Option<&str>,
) -> rushdino_common::Result<Vec<Value>> {
    struct PolicyWinner {
        rank: (bool, i64, i64),
        revision: String,
        value: Value,
        conflict: bool,
    }
    let rows = sqlx::query(
        "SELECT p.id, p.topic, p.path, p.revision, p.locked, k.content, \
                CASE p.scope_kind \
                    WHEN 'all' THEN 0 \
                    WHEN 'connection' THEN 1 \
                    WHEN 'channel_group' THEN 2 \
                    ELSE 4 END AS env_rank, \
                CASE p.subject_kind WHEN 'team' THEN 0 WHEN 'room' THEN 1 ELSE 2 END AS subject_rank \
         FROM context_policy_bindings p \
         JOIN knowledge_revisions k USING(space_id, path, revision) \
         WHERE p.revoked_at IS NULL \
           AND EXISTS(SELECT 1 FROM spaces WHERE id = p.space_id) \
           AND (p.subject_kind = 'team' \
                OR (p.subject_kind = 'bot' AND p.subject_id = ?1) \
                OR (p.subject_kind = 'room' AND EXISTS( \
                    SELECT 1 FROM team_room_members WHERE room_id = p.subject_id AND bot_id = ?1))) \
           AND (p.scope_kind = 'all' \
                OR (p.scope_kind = 'connection' AND ?3 IS NOT NULL AND p.scope_id = ?3) \
                OR (p.scope_kind = 'channel' AND p.scope_id = ?2) \
                OR (p.scope_kind = 'channel_group' AND EXISTS( \
                    SELECT 1 FROM channels c JOIN channels parent \
                    ON c.platform = parent.platform AND c.external_chat_id = parent.external_chat_id \
                    WHERE c.id = ?2 AND parent.id = p.scope_id AND parent.external_thread_id = ''))) \
         ORDER BY p.topic, p.id",
    )
    .bind(bot_id)
    .bind(channel_id)
    .bind(connection_id)
    .fetch_all(pool)
    .await?;

    let mut topics = BTreeMap::<String, PolicyWinner>::new();
    for row in rows {
        let locked: bool = row.get("locked");
        let scope: i64 = row.get("env_rank");
        let subject: i64 = row.get("subject_rank");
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
        let path: String = row.get("path");
        let content: String = row.get("content");
        topics.insert(
            topic.clone(),
            PolicyWinner {
                rank,
                revision,
                value: json!({
                    "topic": clip(&topic, 80),
                    "path": clip(&path, 160),
                    "content": clip(&content, 500),
                }),
                conflict: false,
            },
        );
    }

    Ok(topics
        .into_values()
        .filter(|winner| !winner.conflict)
        .take(POLICIES_LIMIT)
        .map(|winner| winner.value)
        .collect())
}

async fn load_relevant_knowledge(pool: &SqlitePool, bot_id: &str, query_text: &str) -> Vec<Value> {
    let trimmed = query_text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let scopes = vec!["general".to_owned()];
    let (guidance_res, lessons_res) = tokio::join!(
        derived_records::search_guidance(pool, trimmed, 4, &scopes, bot_id, false),
        experience::search(pool, bot_id, trimmed, 4),
    );
    let mut out = Vec::new();
    match guidance_res {
        Ok(records) => {
            for record in records {
                out.push(json!({
                    "source": "guidance",
                    "text": clip(&record.text, 240),
                }));
            }
        }
        Err(error) => {
            tracing::debug!(%bot_id, %error, "channel reply gate guidance search skipped");
        }
    }
    match lessons_res {
        Ok(lessons) => {
            for lesson in lessons {
                if out.len() >= KNOWLEDGE_LIMIT {
                    break;
                }
                out.push(json!({
                    "source": "lesson",
                    "text": clip(&lesson, 240),
                }));
            }
        }
        Err(error) => {
            tracing::debug!(%bot_id, %error, "channel reply gate lesson search skipped");
        }
    }
    out.truncate(KNOWLEDGE_LIMIT);
    out
}

async fn load_channel_tasks(
    pool: &SqlitePool,
    channel_id: &str,
) -> rushdino_common::Result<HashMap<String, Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT assigned_agent, title, status, priority \
         FROM bot_tasks \
         WHERE origin_channel_id = ?1 AND status <> 'completed' AND assigned_agent IS NOT NULL \
         ORDER BY CASE status WHEN 'in_progress' THEN 0 WHEN 'needs_you' THEN 1 ELSE 2 END, \
                  position ASC, updated_at DESC \
         LIMIT 30",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    let mut by_bot: HashMap<String, Vec<Value>> = HashMap::new();
    for row in rows {
        let agent_id: String = row.get("assigned_agent");
        let list = by_bot.entry(agent_id).or_default();
        if list.len() >= TASKS_PER_BOT_LIMIT {
            continue;
        }
        let title: String = row.get("title");
        let status: String = row.get("status");
        let priority: String = row.get("priority");
        list.push(json!({
            "title": clip(&title, 160),
            "status": status,
            "priority": priority,
        }));
    }
    Ok(by_bot)
}

async fn load_recent_messages(
    pool: &SqlitePool,
    channel: &ChannelRow,
    message_row_id: &str,
    chosen_bot_id: &str,
) -> rushdino_common::Result<Vec<Value>> {
    let mut rows = sqlx::query(
        "SELECT m.direction, \
                COALESCE(NULLIF(m.sender_name, ''), m.sender_user_id, 'Unknown') AS sender_name, \
                m.bot_id, \
                b.display_name AS bot_name, \
                m.platform_message_id, \
                COALESCE(m.telegram_reply_to, m.reply_to_platform_message_id) AS reply_to, \
                m.text \
         FROM channel_messages m \
         LEFT JOIN bots b ON b.id = m.bot_id \
         WHERE m.channel_id = ?1 \
           AND m.id <> ?2 \
           AND m.rowid < COALESCE((SELECT rowid FROM channel_messages WHERE id = ?2), 9223372036854775807) \
           AND m.error IS NULL \
           AND ((m.direction = 'out' AND m.state = 'sent') \
                OR (m.direction = 'in' AND m.state IN ('routed', 'skipped') \
                    AND NOT EXISTS (SELECT 1 FROM channel_participants p \
                                    WHERE p.platform = ?3 \
                                      AND p.platform_user_id = m.sender_user_id \
                                      AND p.role = 'blocked'))) \
         ORDER BY m.rowid DESC \
         LIMIT ?4",
    )
    .bind(&channel.id)
    .bind(message_row_id)
    .bind(&channel.platform)
    .bind(RECENT_MESSAGE_LIMIT)
    .fetch_all(pool)
    .await?;
    rows.reverse();
    Ok(rows
        .into_iter()
        .map(|row| {
            let direction: String = row.get("direction");
            let sender_name: String = row.get("sender_name");
            let bot_id: Option<String> = row.get("bot_id");
            let bot_name: Option<String> = row.get("bot_name");
            let message_id: Option<String> = row.get("platform_message_id");
            let reply_to: Option<String> = row.get("reply_to");
            let text: String = row.get("text");
            let (speaker, speaker_type, is_this_bot) = resolve_speaker(
                &direction,
                &sender_name,
                bot_id.as_deref(),
                bot_name.as_deref(),
                chosen_bot_id,
            );
            json!({
                "speaker": speaker,
                "speaker_type": speaker_type,
                "is_this_bot": is_this_bot,
                "message_id": message_id,
                "reply_to_message_id": reply_to,
                "text": clip(&text, 400),
            })
        })
        .collect())
}

async fn load_reply_to_sender(
    pool: &SqlitePool,
    channel: &ChannelRow,
    reply_to_message_id: Option<&str>,
    chosen_bot_id: &str,
) -> rushdino_common::Result<Value> {
    let Some(reply_id) = reply_to_message_id.filter(|s| !s.trim().is_empty()) else {
        return Ok(Value::Null);
    };
    let row = sqlx::query(
        "SELECT m.direction, \
                COALESCE(NULLIF(m.sender_name, ''), m.sender_user_id, 'Unknown') AS sender_name, \
                m.bot_id, \
                b.display_name AS bot_name, \
                m.text \
         FROM channel_messages m \
         LEFT JOIN bots b ON b.id = m.bot_id \
         WHERE m.channel_id = ?1 \
           AND m.platform_message_id = ?2 \
           AND m.error IS NULL \
           AND ((m.direction = 'out' AND m.state = 'sent') \
                OR (m.direction = 'in' AND m.state IN ('routed', 'skipped') \
                    AND NOT EXISTS (SELECT 1 FROM channel_participants p \
                                    WHERE p.platform = ?3 \
                                      AND p.platform_user_id = m.sender_user_id \
                                      AND p.role = 'blocked'))) \
         ORDER BY m.rowid DESC \
         LIMIT 1",
    )
    .bind(&channel.id)
    .bind(reply_id)
    .bind(&channel.platform)
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(row) => {
            let direction: String = row.get("direction");
            let sender_name: String = row.get("sender_name");
            let bot_id: Option<String> = row.get("bot_id");
            let bot_name: Option<String> = row.get("bot_name");
            let text: String = row.get("text");
            let (speaker, speaker_type, is_this_bot) = resolve_speaker(
                &direction,
                &sender_name,
                bot_id.as_deref(),
                bot_name.as_deref(),
                chosen_bot_id,
            );
            json!({
                "speaker": speaker,
                "speaker_type": speaker_type,
                "is_this_bot": is_this_bot,
                "text": clip(&text, 400),
            })
        }
        None => Value::Null,
    })
}

#[allow(clippy::too_many_arguments)]
async fn build_state(
    pool: &SqlitePool,
    agent_manager: &AgentManager,
    channel: &ChannelRow,
    seats: &[SeatAccount],
    chosen_seat: &SeatAccount,
    inbound: &InboundMessage,
    sender_role: &str,
    message_row_id: &str,
    connection_id: Option<&str>,
) -> rushdino_common::Result<(Value, bool)> {
    let (try_res, relevant_knowledge) = tokio::join!(
        async {
            tokio::try_join!(
                load_channel_memory(pool, &channel.id),
                load_channel_tasks(pool, &channel.id),
                load_recent_messages(pool, channel, message_row_id, &chosen_seat.bot_id),
                load_reply_to_sender(
                    pool,
                    channel,
                    inbound.reply_to_message_id.as_deref(),
                    &chosen_seat.bot_id,
                ),
                load_bot_self_context(pool, &chosen_seat.bot_id),
                load_active_policies(pool, &chosen_seat.bot_id, &channel.id, connection_id),
            )
        },
        load_relevant_knowledge(pool, &chosen_seat.bot_id, &inbound.text),
    );
    let (
        (memory_headline, standing_instructions, memory_items),
        tasks_by_bot,
        recent_messages,
        reply_to_sender,
        (self_rules, seat_notes),
        policies,
    ) = try_res?;

    let bot_tpl = bot_template(agent_manager, &chosen_seat.bot_id);
    let bot_tasks = tasks_by_bot
        .get(&chosen_seat.bot_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let bot = bot_profile_json(
        chosen_seat,
        bot_tpl.as_ref(),
        bot_tasks,
        Some(BotSelfExtra {
            self_rules,
            seat_notes,
            policies: &policies,
            relevant_knowledge: &relevant_knowledge,
        }),
    );

    let teammates: Vec<Value> = seats
        .iter()
        .filter(|seat| seat.role != "observer" && seat.bot_id != chosen_seat.bot_id)
        .map(|seat| {
            let tpl = bot_template(agent_manager, &seat.bot_id);
            let tasks = tasks_by_bot
                .get(&seat.bot_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            bot_profile_json(seat, tpl.as_ref(), tasks, None)
        })
        .collect();
    let has_teammates = !teammates.is_empty();

    let state = json!({
        "channel": {
            "platform": channel.platform,
            "kind": channel.kind,
            "title": clip(&channel.title, 120),
            "operator_notes": opt_clip(Some(&channel.notes), 500),
            "standing_instructions": standing_instructions,
            "memory_headline": memory_headline,
            "memory_items": memory_items,
        },
        "bot": bot,
        "teammates": teammates,
        "recent_messages": recent_messages,
        "current_message": {
            "sender_name": clip(&inbound.sender_name, 120),
            "sender_role": sender_role,
            "mentions": inbound.mentions,
            "reply_to_message_id": inbound.reply_to_message_id,
            "reply_to_sender": reply_to_sender,
            "indirect": inbound.indirect,
            "text": clip(&inbound.text, 1500),
        }
    });
    Ok((state, has_teammates))
}

/// Evaluates whether `chosen_seat` should reply to an ambient message in `channel`.
/// Fails open (`GateDecision::Reply`) on DB/Jev errors or timeouts.
#[allow(clippy::too_many_arguments)]
pub(super) async fn evaluate(
    jev: &JevClient,
    pool: &SqlitePool,
    agent_manager: &AgentManager,
    channel: &ChannelRow,
    seats: &[SeatAccount],
    chosen_seat: &SeatAccount,
    inbound: &InboundMessage,
    sender_role: &str,
    message_row_id: &str,
    connection_id: Option<&str>,
) -> GateDecision {
    let (state, has_teammates) = match build_state(
        pool,
        agent_manager,
        channel,
        seats,
        chosen_seat,
        inbound,
        sender_role,
        message_row_id,
        connection_id,
    )
    .await
    {
        Ok(built) => built,
        Err(error) => {
            tracing::warn!(
                channel_id = %channel.id,
                bot_id = %chosen_seat.bot_id,
                %error,
                "failed to build Jev channel reply-gate context; failing open"
            );
            return GateDecision::Reply;
        }
    };

    match tokio::time::timeout(GATE_TIMEOUT, jev.judge_channel_reply(state, has_teammates)).await {
        Ok(Ok(scores)) => {
            let decision = decide(&scores);
            tracing::debug!(
                channel_id = %channel.id,
                platform = %channel.platform,
                bot_id = %chosen_seat.bot_id,
                needs_bot_response = scores.needs_bot_response,
                allowed_by_agreements = scores.allowed_by_agreements,
                has_relevant_knowledge = scores.has_relevant_knowledge,
                teammate_better_suited = ?scores.teammate_better_suited,
                decision = decision.as_str(),
                "Jev channel reply gate evaluated"
            );
            decision
        }
        Ok(Err(error)) => {
            tracing::warn!(
                channel_id = %channel.id,
                platform = %channel.platform,
                bot_id = %chosen_seat.bot_id,
                %error,
                "Jev channel reply gate request failed; failing open"
            );
            GateDecision::Reply
        }
        Err(_) => {
            tracing::warn!(
                channel_id = %channel.id,
                platform = %channel.platform,
                bot_id = %chosen_seat.bot_id,
                timeout_ms = GATE_TIMEOUT.as_millis() as u64,
                "Jev channel reply gate timed out; failing open"
            );
            GateDecision::Reply
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{extract::State, routing::post, Json, Router};

    use rushdino_agent::AgentManager;

    use super::*;
    use crate::channels::ChannelKind;

    #[test]
    fn threshold_logic_separates_reply_and_skip() {
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.50,
                allowed_by_agreements: 0.50,
                has_relevant_knowledge: 0.50,
                teammate_better_suited: None,
            }),
            GateDecision::Reply
        );
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.49,
                allowed_by_agreements: 0.90,
                has_relevant_knowledge: 0.90,
                teammate_better_suited: Some(0.10),
            }),
            GateDecision::Skip
        );
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.90,
                allowed_by_agreements: 0.49,
                has_relevant_knowledge: 0.90,
                teammate_better_suited: Some(0.10),
            }),
            GateDecision::Skip
        );
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.90,
                allowed_by_agreements: 0.90,
                has_relevant_knowledge: 0.49,
                teammate_better_suited: Some(0.10),
            }),
            GateDecision::Skip
        );
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.90,
                allowed_by_agreements: 0.80,
                has_relevant_knowledge: 0.80,
                teammate_better_suited: Some(0.65),
            }),
            GateDecision::Skip
        );
        assert_eq!(
            decide(&ChannelReplyScores {
                needs_bot_response: 0.90,
                allowed_by_agreements: 0.80,
                has_relevant_knowledge: 0.80,
                teammate_better_suited: Some(0.64),
            }),
            GateDecision::Reply
        );
    }

    #[tokio::test]
    async fn evaluate_builds_agreements_and_knowledge_context_and_handles_verdicts() {
        const DESIGN_ID: &str = "00000000-0000-4000-8000-000000000002";
        let dir = tempfile::tempdir().unwrap();
        let pool = rushdino_common::test_db::file_pool(&dir.path().join("data.db"))
            .await
            .unwrap();
        let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        sqlx::query(
            "INSERT INTO bots (id, slug, display_name, description, system_prompt, rules, claim_tags, skills, is_main, inbox_enabled) \
             VALUES (?1, 'design', 'Mica', 'UI & visual design specialist', 'Act as UI charter owner; never quote prices.', 'Only answer design reviews', 'design,figma,ui', 'ui-critique,color-tokens', 0, 1)",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE bots SET description = 'Team coordinator', rules = 'Greet newcomers cleanly' WHERE id = ?1",
        )
        .bind(&main_id)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO bot_self_rules (bot_id, text, updated_at) \
             VALUES (?1, 'Always check hover contrast ratios before suggesting token colors.', '2026-01-01T00:00:00Z')",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bot_seat_notes (bot_id, version, text, source, created_at) \
             VALUES (?1, 1, 'Design token palette v2 uses indigo accent for hover states.', 'self', '2026-01-01T00:00:00Z')",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO channels (id, platform, external_chat_id, external_thread_id, kind, title, state, notes, headline, conversation_id, created_at, updated_at) \
             VALUES ('ch-1', 'telegram', '-100', '', 'group', 'Product Group', 'active', 'Keep replies concise.', 'Release v2 coordination', 'channel-ch-1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO channel_seats (channel_id, bot_id, role) VALUES ('ch-1', ?1, 'lead'), ('ch-1', ?2, 'member')",
        )
        .bind(&main_id)
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO channel_memory_items (id, channel_id, kind, text, created_at, updated_at) \
             VALUES ('mem-1', 'ch-1', 'about', 'Design sprint wraps Friday', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'), \
                    ('mem-inst', 'ch-1', 'instruction', 'Never share internal deploy timelines here.', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Active policy binding for this channel's bot + space + knowledge revision.
        sqlx::query(
            "INSERT INTO spaces (id, name, path) VALUES ('sp-1', 'Team Policy', '/tmp/sp-1')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO knowledge_revisions (space_id, path, revision, content) \
             VALUES ('sp-1', 'policies/telegram-group.md', 'rev-1', 'Use shared button hover tokens only; escalate pricing questions.')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO context_policy_bindings (id, subject_kind, subject_id, scope_kind, scope_id, topic, locked, space_id, path, revision, activated_by) \
             VALUES ('pol-1', 'bot', ?1, 'channel', 'ch-1', 'group-conduct', 0, 'sp-1', 'policies/telegram-group.md', 'rev-1', 'operator')",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();

        // Shareable team guidance + private bot guidance (must be excluded) + portable lesson.
        sqlx::query(
            "INSERT INTO observations (id, source_id, provenance, kind, content, created_at) \
             VALUES ('obs-share', 'src-share', 'agent', 'agent_note', 'Shared hover token rule', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO derived_records (id, kind, subject, attribute, claim_scope, memory_scope, polarity, conditions, target, tier, text, evidence_json, status, created_at, updated_at, team_delivery_eligible) \
             VALUES ('guid-team', 'guidance', 'ui', 'hover', 'global', 'general', 'positive', '', 'team', 'long_term', 'Verify light and dark hover color contrast ratios.', '[\"obs-share\"]', 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1), \
                    ('guid-priv', 'guidance', 'ui', 'hover', 'global', 'general', 'positive', '', 'agent:' || ?1, 'long_term', 'SECRET private personal hover color note.', '[\"obs-share\"]', 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 0)",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO bot_personal_lessons (bot_id, lesson, search_text, created_at) \
             VALUES (?1, 'Check hover contrast on tinted surfaces before replying.', 'check hover contrast on tinted surfaces before replying', '2026-01-01T00:00:00Z')",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO channel_participants (platform, platform_user_id, display_name, username, role, updated_at) \
             VALUES ('telegram', '99', 'Spammer', NULL, 'blocked', '2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .unwrap();
        for (id, dir_val, sender_uid, sender_name, bot_id, pmid, reply_to, text, state) in [
            (
                "m1",
                "in",
                Some("11"),
                Some("Alice"),
                None,
                "10",
                None,
                "Can we check the button spacing?",
                "skipped",
            ),
            (
                "m2",
                "out",
                None,
                None,
                Some(DESIGN_ID),
                "11",
                Some("10"),
                "Sure, adjusting to 8px now.",
                "sent",
            ),
            (
                "m-blocked",
                "in",
                Some("99"),
                Some("Spammer"),
                None,
                "12",
                None,
                "blocked spam",
                "routed",
            ),
            (
                "m-held",
                "in",
                Some("11"),
                Some("Alice"),
                None,
                "13",
                None,
                "held text",
                "held",
            ),
            (
                "m-cur",
                "in",
                Some("12"),
                Some("Bob"),
                None,
                "14",
                Some("11"),
                "Looks clean now, what about the hover color?",
                "received",
            ),
        ] {
            sqlx::query(
                "INSERT INTO channel_messages (id, channel_id, direction, sender_user_id, sender_name, bot_id, platform_message_id, reply_to_platform_message_id, text, state, created_at, updated_at) \
                 VALUES (?1, 'ch-1', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '2026-01-01T00:01:00Z', '2026-01-01T00:01:00Z')",
            )
            .bind(id)
            .bind(dir_val)
            .bind(sender_uid)
            .bind(sender_name)
            .bind(bot_id)
            .bind(pmid)
            .bind(reply_to)
            .bind(text)
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO bot_tasks (id, title, description, status, priority, assigned_agent, position, created_at, updated_at, origin_channel_id) \
             VALUES ('t-ch', 'Polish button spacing', '', 'in_progress', 'high', ?1, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'ch-1'), \
                    ('t-priv', 'Secret Desktop Task', '', 'in_progress', 'high', ?1, 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', NULL), \
                    ('t-done', 'Completed Channel Task', '', 'completed', 'low', ?1, 2, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'ch-1')",
        )
        .bind(DESIGN_ID)
        .execute(&pool)
        .await
        .unwrap();

        let agent_manager =
            AgentManager::with_pool(Arc::new(pool.clone()), dir.path().join("agents"));
        agent_manager.hydrate().await.unwrap();
        let channel = ChannelRow {
            id: "ch-1".to_owned(),
            platform: "telegram".to_owned(),
            kind: "group".to_owned(),
            title: "Product Group".to_owned(),
            state: "active".to_owned(),
            notes: "Keep replies concise.".to_owned(),
        };
        let seats = vec![
            SeatAccount {
                bot_id: main_id.clone(),
                bot_name: "Dino".to_owned(),
                slug: "main".to_owned(),
                role: "lead".to_owned(),
                username: Some("dinobot".to_owned()),
            },
            SeatAccount {
                bot_id: DESIGN_ID.to_owned(),
                bot_name: "Mica".to_owned(),
                slug: "design".to_owned(),
                role: "member".to_owned(),
                username: Some("micabot".to_owned()),
            },
        ];
        let inbound = InboundMessage {
            platform: "telegram",
            bot_id: DESIGN_ID.to_owned(),
            chat_id: "-100".to_owned(),
            thread_id: String::new(),
            kind: ChannelKind::Group,
            title: "Product Group".to_owned(),
            message_id: "14".to_owned(),
            sender_user_id: "12".to_owned(),
            sender_name: "Bob".to_owned(),
            sender_username: Some("bob".to_owned()),
            sender_is_operator: false,
            indirect: false,
            text: "Looks clean now, what about the hover color?".to_owned(),
            mentions: Vec::new(),
            reply_to_username: None,
            reply_to_message_id: Some("11".to_owned()),
        };

        let captured: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let mode: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("reply"));
        let app = Router::new()
            .route(
                "/jev",
                post({
                    let captured = Arc::clone(&captured);
                    let mode = Arc::clone(&mode);
                    move |State(_): State<()>, Json(req): Json<Value>| {
                        let captured = Arc::clone(&captured);
                        let mode = Arc::clone(&mode);
                        async move {
                            captured.lock().unwrap().push(req);
                            let verdict = *mode.lock().unwrap();
                            match verdict {
                                "reply" => (
                                    axum::http::StatusCode::OK,
                                    Json(json!({
                                        "model": "jev-latest",
                                        "answers": {
                                            "needs_bot_response": { "type": "noul", "noul": 0.91 },
                                            "allowed_by_agreements": { "type": "noul", "noul": 0.90 },
                                            "has_relevant_knowledge": { "type": "noul", "noul": 0.88 },
                                            "teammate_better_suited": { "type": "noul", "noul": 0.12 }
                                        }
                                    })),
                                ),
                                "skip_agreements" => (
                                    axum::http::StatusCode::OK,
                                    Json(json!({
                                        "model": "jev-latest",
                                        "answers": {
                                            "needs_bot_response": { "type": "noul", "noul": 0.90 },
                                            "allowed_by_agreements": { "type": "noul", "noul": 0.20 },
                                            "has_relevant_knowledge": { "type": "noul", "noul": 0.90 },
                                            "teammate_better_suited": { "type": "noul", "noul": 0.10 }
                                        }
                                    })),
                                ),
                                "skip_knowledge" => (
                                    axum::http::StatusCode::OK,
                                    Json(json!({
                                        "model": "jev-latest",
                                        "answers": {
                                            "needs_bot_response": { "type": "noul", "noul": 0.90 },
                                            "allowed_by_agreements": { "type": "noul", "noul": 0.90 },
                                            "has_relevant_knowledge": { "type": "noul", "noul": 0.25 },
                                            "teammate_better_suited": { "type": "noul", "noul": 0.10 }
                                        }
                                    })),
                                ),
                                _ => (
                                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                    Json(json!({ "error": "boom" })),
                                ),
                            }
                        }
                    }
                }),
            )
            .with_state(());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let jev = JevClient::with_endpoint("test-key", format!("http://{addr}/jev")).unwrap();

        let d1 = evaluate(
            &jev,
            &pool,
            &agent_manager,
            &channel,
            &seats,
            &seats[1],
            &inbound,
            "customer",
            "m-cur",
            None,
        )
        .await;
        assert_eq!(d1, GateDecision::Reply);

        let req = captured.lock().unwrap().pop().unwrap();
        let state = &req["state"];
        assert_eq!(
            state["channel"]["memory_headline"],
            "Release v2 coordination"
        );
        assert_eq!(
            state["channel"]["standing_instructions"],
            json!(["Never share internal deploy timelines here."])
        );
        assert_eq!(
            state["channel"]["memory_items"].as_array().unwrap().len(),
            1
        );
        assert_eq!(state["bot"]["seat_role"], "member");
        assert_eq!(
            state["bot"]["charter"],
            "Act as UI charter owner; never quote prices."
        );
        assert_eq!(state["bot"]["rules"], "Only answer design reviews");
        assert_eq!(
            state["bot"]["self_rules"],
            "Always check hover contrast ratios before suggesting token colors."
        );
        assert_eq!(state["bot"]["skills"], "ui-critique,color-tokens");
        assert_eq!(
            state["bot"]["seat_notes"],
            "Design token palette v2 uses indigo accent for hover states."
        );
        assert_eq!(state["bot"]["policies"].as_array().unwrap().len(), 1);
        assert_eq!(state["bot"]["policies"][0]["topic"], "group-conduct");
        let knowledge_json = state["bot"]["relevant_knowledge"].to_string();
        assert!(
            knowledge_json.contains("Verify light and dark hover color contrast ratios"),
            "{knowledge_json}"
        );
        assert!(
            knowledge_json.contains("Check hover contrast on tinted surfaces before replying"),
            "{knowledge_json}"
        );
        assert!(
            !knowledge_json.contains("SECRET private personal hover color note"),
            "{knowledge_json}"
        );
        assert_eq!(state["bot"]["channel_tasks"].as_array().unwrap().len(), 1);
        assert_eq!(
            state["bot"]["channel_tasks"][0]["title"],
            "Polish button spacing"
        );
        assert_eq!(state["teammates"].as_array().unwrap().len(), 1);
        assert_eq!(state["teammates"][0]["seat_role"], "lead");
        // Only m1 (skipped) and m2 (sent) should be in recent_messages; blocked/held/current excluded.
        let recent = state["recent_messages"].as_array().unwrap();
        assert_eq!(recent.len(), 2, "{recent:?}");
        assert_eq!(recent[0]["speaker"], "Alice");
        assert_eq!(recent[0]["speaker_type"], "human");
        assert_eq!(recent[1]["speaker"], "Mica");
        assert_eq!(recent[1]["speaker_type"], "bot");
        assert_eq!(recent[1]["is_this_bot"], true);
        assert_eq!(
            state["current_message"]["reply_to_sender"]["speaker"],
            "Mica"
        );
        assert_eq!(
            state["current_message"]["reply_to_sender"]["is_this_bot"],
            true
        );

        *mode.lock().unwrap() = "skip_agreements";
        assert_eq!(
            evaluate(
                &jev,
                &pool,
                &agent_manager,
                &channel,
                &seats,
                &seats[1],
                &inbound,
                "customer",
                "m-cur",
                None,
            )
            .await,
            GateDecision::Skip
        );

        *mode.lock().unwrap() = "skip_knowledge";
        assert_eq!(
            evaluate(
                &jev,
                &pool,
                &agent_manager,
                &channel,
                &seats,
                &seats[1],
                &inbound,
                "customer",
                "m-cur",
                None,
            )
            .await,
            GateDecision::Skip
        );

        *mode.lock().unwrap() = "error";
        assert_eq!(
            evaluate(
                &jev,
                &pool,
                &agent_manager,
                &channel,
                &seats,
                &seats[1],
                &inbound,
                "customer",
                "m-cur",
                None,
            )
            .await,
            GateDecision::Reply
        );

        server.abort();
    }
}
