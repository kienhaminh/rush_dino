//! Group turns on the ordinary inbox queue: whom a post wakes, what a woken bot reads, and what
//! its answer does.
use std::sync::Arc;

use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    AppError, Result,
};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::{
    agent_message_store::{
        insert_structured, AgentMessageState, AgentMessageStore, SendMessageOptions,
    },
    runtime_context::OperatorMessage,
};

pub const GROUP_SENDER: &str = "system:group";
pub(crate) const STOPPED: &str = "stopped by the operator";
const NO_REPLY: &str = "[NO_REPLY]";
/// Messages of the chat a turn reads.
const HISTORY: i64 = 20;
/// Maximum wakes allowed per root message to prevent bot-to-bot ping-pong loops.
const MAX_BOT_CHAIN_WAKES: i64 = 12;
/// Maximum other members woken by an unmentioned bot post.
const MAX_OPEN_WAKES: usize = 4;
/// A bot that can take a turn now, as a condition on `bots b`.
const AVAILABLE: &str = "(b.is_main=1 OR (b.inbox_enabled=1 AND NOT EXISTS(\
    SELECT 1 FROM auto_pause ap WHERE ap.item_kind='agent' AND ap.item_id=b.id AND ap.paused_at IS NOT NULL)))";

pub fn is_group_sender(sender: &str) -> bool {
    sender == GROUP_SENDER
}

pub fn group_of_conversation(conversation: &str) -> Option<&str> {
    let (group, bot) = conversation.strip_prefix("group:")?.split_once(':')?;
    (!group.is_empty() && !bot.is_empty()).then_some(group)
}

pub fn conversation_id(group: &str, bot: &str) -> String {
    format!("group:{group}:{bot}")
}

fn clip(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_owned();
    }
    let mut clipped: String = trimmed.chars().take(max).collect();
    clipped.push('…');
    clipped
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Whom a post names.
#[derive(Debug, Default)]
pub(super) struct Named {
    pub operator: bool,
    /// Members by `@slug`, without the author.
    pub members: Vec<String>,
}

pub(super) async fn named(
    conn: &mut SqliteConnection,
    group: &str,
    body: &str,
    author: &str,
) -> Result<Named> {
    let mentions: Vec<_> = body
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '@'))
        .filter_map(|word| word.strip_prefix('@'))
        .filter(|name| !name.is_empty())
        .collect();
    if mentions.is_empty() {
        return Ok(Named::default());
    }
    let members: Vec<(String, String)> = sqlx::query_as(
        "SELECT b.id,b.slug FROM group_members m JOIN bots b ON b.id=m.bot_id WHERE m.group_id=? ORDER BY b.slug",
    )
    .bind(group)
    .fetch_all(conn)
    .await?;
    Ok(Named {
        operator: mentions
            .iter()
            .any(|name| name.eq_ignore_ascii_case("operator")),
        members: members
            .into_iter()
            .filter(|(id, slug)| {
                id != author
                    && mentions.iter().any(|name| {
                        name.eq_ignore_ascii_case(slug) || name.eq_ignore_ascii_case(id)
                    })
            })
            .map(|(id, _)| id)
            .collect(),
    })
}

/// The bots a new post is for: those it names, else the bot it replies to. `None` is open.
pub(super) async fn addressed(
    conn: &mut SqliteConnection,
    group: &str,
    body: &str,
    author: &str,
    parent: Option<&str>,
) -> Result<Option<Vec<String>>> {
    let named = named(conn, group, body, author).await?;
    if named.operator || !named.members.is_empty() {
        return Ok(Some(named.members));
    }
    let Some(parent) = parent else {
        return Ok(None);
    };
    Ok(author_of(conn, group, parent, author)
        .await?
        .map(|bot| vec![bot]))
}

/// The member who wrote a post, unless that is `reader` itself.
async fn author_of(
    conn: &mut SqliteConnection,
    group: &str,
    post: &str,
    reader: &str,
) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT p.author FROM group_messages p JOIN group_members m ON m.group_id=p.group_id AND m.bot_id=p.author \
         WHERE p.id=? AND p.group_id=? AND p.author<>?",
    )
    .bind(post)
    .bind(group)
    .bind(reader)
    .fetch_optional(conn)
    .await?)
}

async fn is_available(conn: &mut SqliteConnection, group: &str, bot: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM group_members m JOIN bots b ON b.id=m.bot_id \
         WHERE m.group_id=? AND m.bot_id=? AND {AVAILABLE})"
    ))
    .bind(group)
    .bind(bot)
    .fetch_one(conn)
    .await?)
}

/// Decides which bots should wake for a new post:
/// 1. Explicit `@mention`s (only `@operator` wakes nobody).
/// 2. Reply to a member bot's message wakes that bot.
/// 3. Unmentioned operator message wakes the lead (or first available member if lead is paused).
/// 4. Unmentioned bot post wakes up to `MAX_OPEN_WAKES` other available members.
pub(super) async fn targets_for_post(
    conn: &mut SqliteConnection,
    group: &str,
    lead: &str,
    body: &str,
    author: &str,
    parent: Option<&str>,
) -> Result<Vec<String>> {
    if let Some(bots) = addressed(conn, group, body, author, parent).await? {
        return Ok(bots);
    }
    if author == "operator" {
        if is_available(conn, group, lead).await? {
            return Ok(vec![lead.to_owned()]);
        }
        let fallback: Option<String> = sqlx::query_scalar(&format!(
            "SELECT m.bot_id FROM group_members m JOIN bots b ON b.id=m.bot_id \
             WHERE m.group_id=? AND {AVAILABLE} ORDER BY b.is_main DESC, b.slug LIMIT 1"
        ))
        .bind(group)
        .fetch_optional(conn)
        .await?;
        return Ok(fallback.into_iter().collect());
    }
    Ok(sqlx::query_scalar(&format!(
        "SELECT m.bot_id FROM group_members m JOIN bots b ON b.id=m.bot_id \
         WHERE m.group_id=? AND m.bot_id<>? AND {AVAILABLE} ORDER BY b.slug LIMIT ?"
    ))
    .bind(group)
    .bind(author)
    .bind(MAX_OPEN_WAKES as i64)
    .fetch_all(conn)
    .await?)
}

/// Queues one group wake on the bot's inbox. Returns false if the bot is unavailable or removed.
pub(super) async fn wake_bot(
    conn: &mut SqliteConnection,
    group: &str,
    bot: &str,
    post: &str,
    root: &str,
) -> Result<bool> {
    if !is_available(conn, group, bot).await? {
        return Ok(false);
    }
    let id = Uuid::new_v4().to_string();
    let mission_id = super::mission(conn, group).await?;
    insert_structured(
        conn,
        SendMessageOptions {
            id: Some(id.clone()),
            from: GROUP_SENDER.into(),
            to: bot.to_owned(),
            content: "A group has a new message for you.".into(),
            state: AgentMessageState::Pending,
            kind: Some("group".into()),
            source_conversation_id: Some(format!("group:{group}")),
            mission_id,
            ..Default::default()
        },
    )
    .await?;
    let created = now();
    sqlx::query(
        "INSERT INTO group_wakes(message_id,group_id,group_message_id,bot_id,root_operator_id,phase,task_id,created_at) \
         VALUES(?,?,?,?,?,'reply',NULL,?)",
    )
    .bind(&id)
    .bind(group)
    .bind(post)
    .bind(bot)
    .bind(root)
    .bind(&created)
    .execute(&mut *conn)
    .await?;
    rushdino_context::link_wake_origin_in(
        conn,
        &rushdino_context::msg_node_id(&id),
        "woke_from",
        &rushdino_context::gmsg_node_id(post),
        &created,
    )
    .await?;
    Ok(true)
}

pub struct GroupTurnInput {
    pub conversation_id: String,
    pub prompt: String,
    pub trigger_body: String,
    pub ephemeral_context: Message,
}

/// None means the bot was removed or the wake no longer exists and must be skipped.
pub async fn turn_input(pool: &SqlitePool, message: &str) -> Result<Option<GroupTurnInput>> {
    let mut conn = pool.acquire().await?;
    let row = sqlx::query(
        "SELECT w.group_id,w.bot_id,b.slug,b.description,g.title,g.space_id, \
           s.name AS space_name,p.id AS post,p.body,p.parent_id,p.author,ab.slug AS author_slug,g.lead,lb.slug AS lead_slug \
         FROM group_wakes w \
         JOIN bot_messages a ON a.id=w.message_id \
         JOIN bots b ON b.id=w.bot_id \
         JOIN group_chats g ON g.id=w.group_id \
         LEFT JOIN bots lb ON lb.id=g.lead \
         JOIN group_messages p ON p.id=w.group_message_id \
         LEFT JOIN bots ab ON ab.id=p.author \
         JOIN group_members m ON m.group_id=w.group_id AND m.bot_id=w.bot_id \
         LEFT JOIN spaces s ON s.id=g.space_id \
         WHERE w.message_id=? AND w.cancelled=0 AND a.state IN ('pending','processing')",
    )
    .bind(message)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let group: String = row.get("group_id");
    let bot: String = row.get("bot_id");
    let slug: String = row.get("slug");
    let lead: String = row
        .get::<Option<String>, _>("lead_slug")
        .unwrap_or_else(|| row.get("lead"));
    let mates: Vec<String> = sqlx::query_scalar(
        "SELECT '@'||b.slug FROM group_members m JOIN bots b ON b.id=m.bot_id \
         WHERE m.group_id=? AND b.id<>? ORDER BY b.slug",
    )
    .bind(&group)
    .bind(&bot)
    .fetch_all(&mut *conn)
    .await?;
    let space = match super::file_card(&mut conn, &group).await? {
        Some(card) => card,
        None => row
            .get::<Option<String>, _>("space_id")
            .map(|id| {
                format!(
                    chat_prompt!(group.space),
                    row.get::<Option<String>, _>("space_name")
                        .unwrap_or_default(),
                    id = id
                )
            })
            .unwrap_or_default(),
    };
    let author = speaker(row.get("author_slug"), &row.get::<String, _>("author"));
    let parent = match row.get::<Option<String>, _>("parent_id") {
        Some(parent) => {
            let body: Option<String> =
                sqlx::query_scalar("SELECT body FROM group_messages WHERE id=? AND group_id=?")
                    .bind(parent)
                    .bind(&group)
                    .fetch_optional(&mut *conn)
                    .await?;
            body.map(|text| format!("\n(in reply to: {})", clip(&text, 2000)))
                .unwrap_or_default()
        }
        None => String::new(),
    };
    let history = sqlx::query(
        "SELECT p.author,b.slug,p.body FROM group_messages p LEFT JOIN bots b ON b.id=p.author \
         WHERE p.group_id=? AND p.id<>? ORDER BY p.seq DESC LIMIT ?",
    )
    .bind(&group)
    .bind(row.get::<String, _>("post"))
    .bind(HISTORY)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .rev()
    .map(|row| {
        format!(
            "{}: {}",
            speaker(row.get("slug"), &row.get::<String, _>("author")),
            clip(&row.get::<String, _>("body"), 600)
        )
    })
    .collect::<Vec<_>>()
    .join("\n\n");
    let trigger_body = clip(&row.get::<String, _>("body"), 8000);
    let prompt = format!(
        chat_prompt!(group.message),
        title = row.get::<String, _>("title"),
        mates = mates.join(", "),
        lead = if lead == slug {
            "you".to_owned()
        } else {
            format!("@{lead}")
        },
        slug = slug,
        bot = bot,
        role = clip(&row.get::<String, _>("description"), 500),
        space = space,
        NO_REPLY = NO_REPLY,
        author = author,
        body = trigger_body,
        parent = parent,
    );
    let context_body = format!(chat_prompt!(group.context), history = history);
    let mut ephemeral_context =
        Message::new(format!("group-context:{message}"), Role::User, context_body);
    ephemeral_context.is_ephemeral = Some(true);
    Ok(Some(GroupTurnInput {
        conversation_id: conversation_id(&group, &bot),
        prompt,
        trigger_body,
        ephemeral_context,
    }))
}

fn speaker(slug: Option<String>, author: &str) -> String {
    match slug {
        Some(slug) => format!("@{slug}"),
        None if is_group_sender(author) => "(group)".to_owned(),
        None => author.to_owned(),
    }
}

/// Hands a running turn what the operator wrote to its bot in the meantime, so the work goes on
/// with it instead of starting another turn after this one.
pub(crate) async fn absorb(pool: &Arc<SqlitePool>, conversation: &str, run: &str) -> Result<()> {
    let queued = "SELECT w.message_id,p.body FROM group_wakes w \
         JOIN bot_messages a ON a.id=w.message_id JOIN group_messages p ON p.id=w.group_message_id \
         WHERE 'group:'||w.group_id||':'||w.bot_id=? AND w.phase='reply' AND w.cancelled=0 \
           AND a.state='pending' AND p.author='operator' ORDER BY p.seq";
    // Read first: most rounds of a turn find nothing, and need no writer lock.
    let waiting: Vec<(String, String)> = sqlx::query_as(queued)
        .bind(conversation)
        .fetch_all(pool.as_ref())
        .await?;
    if waiting.is_empty() {
        return Ok(());
    }
    let transcript = crate::conversation::ConversationManager::new(pool.clone());
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let waiting: Vec<(String, String)> = sqlx::query_as(queued)
        .bind(conversation)
        .fetch_all(&mut *tx)
        .await?;
    for (wake, body) in waiting {
        let message = Message::new(Uuid::new_v4().to_string(), Role::User, body);
        transcript
            .insert_message(&mut tx, conversation, &message, false)
            .await?;
        sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES(?,?,?)")
            .bind(run)
            .bind(&wake)
            .bind(&message.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE bot_messages SET state='processed',read=1 WHERE id=?")
            .bind(&wake)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// What the operator wrote in the chain a bot is taking a turn in, in their own words. The
/// newest goes by `request`, the ID the bot reads.
pub(crate) async fn operator_words(
    pool: &SqlitePool,
    conversation: &str,
    request: &str,
) -> Result<Vec<OperatorMessage>> {
    let posts: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id,body,created_at FROM group_messages WHERE author='operator' AND root_operator_id=( \
           SELECT w.root_operator_id FROM group_wakes w JOIN bot_messages a ON a.id=w.message_id \
           WHERE 'group:'||w.group_id||':'||w.bot_id=? AND w.cancelled=0 AND a.state='processing' \
           ORDER BY w.rowid DESC LIMIT 1) \
         ORDER BY seq DESC",
    )
    .bind(conversation)
    .fetch_all(pool)
    .await?;
    posts
        .into_iter()
        .enumerate()
        .map(|(age, (id, text, at))| {
            Ok(OperatorMessage {
                id: if age == 0 { request.to_owned() } else { id },
                text,
                conversation_id: conversation.to_owned(),
                said_at: chrono::DateTime::parse_from_rfc3339(&at)
                    .map_err(|error| AppError::Agent(format!("invalid group post time: {error}")))?
                    .with_timezone(&chrono::Utc),
            })
        })
        .collect()
}

pub async fn skip(store: &AgentMessageStore, message: &str) -> Result<()> {
    sqlx::query("UPDATE bot_messages SET state='failed',failure_reason='group membership changed' WHERE id=? AND state IN ('pending','processing')")
        .bind(message)
        .execute(store.pool().as_ref())
        .await?;
    Ok(())
}

/// Posts a finished turn's answer and wakes any teammates explicitly `@mention`ed (bounded by
/// `MAX_BOT_CHAIN_WAKES` per root message to prevent loops).
pub async fn after_turn(store: &AgentMessageStore, message: &str, response: &str) -> Result<()> {
    let answer = response.trim();
    if answer.is_empty() {
        return Err(AppError::Agent(
            "group turn returned an empty response".into(),
        ));
    }
    let pool = store.pool();
    // Serialize completion with membership changes.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query(
        "SELECT w.group_id,w.group_message_id,w.bot_id,w.root_operator_id \
         FROM group_wakes w \
         JOIN bot_messages a ON a.id=w.message_id \
         JOIN group_members m ON m.group_id=w.group_id AND m.bot_id=w.bot_id \
         WHERE w.message_id=? AND w.cancelled=0 AND a.state IN ('pending','processing')",
    )
    .bind(message)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let group: String = row.get("group_id");
    let asked_in: String = row.get("group_message_id");
    let bot: String = row.get("bot_id");
    let root: String = row.get("root_operator_id");
    sqlx::query("UPDATE bot_messages SET state='processed',failure_reason=NULL WHERE id=?")
        .bind(message)
        .execute(&mut *tx)
        .await?;
    // Silence and repeated answers acknowledge the delivery without another post.
    let silent = answer == NO_REPLY
        || sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=? AND root_operator_id=? AND author=? AND body=?)",
        )
        .bind(&group)
        .bind(&root)
        .bind(&bot)
        .bind(answer)
        .fetch_one(&mut *tx)
        .await?;
    let mut woke = false;
    if !silent {
        let post = Uuid::new_v4().to_string();
        let timestamp = now();
        sqlx::query(
            "INSERT INTO group_messages(id,group_id,seq,author,body,parent_id,root_operator_id,wake_message_id,created_at) \
             SELECT ?,?,COALESCE(MAX(seq),0)+1,?,?,?,?,?,? FROM group_messages WHERE group_id=?",
        )
        .bind(&post)
        .bind(&group)
        .bind(&bot)
        .bind(answer)
        .bind(&asked_in)
        .bind(&root)
        .bind(message)
        .bind(&timestamp)
        .bind(&group)
        .execute(&mut *tx)
        .await?;
        rushdino_context::sync_group_message_in(
            &mut tx,
            &rushdino_context::GroupMessageGraphRecord {
                id: post.clone(),
                group_id: group.clone(),
                author: bot.clone(),
                body: answer.to_owned(),
                parent_id: Some(asked_in.clone()),
                created_at: timestamp.clone(),
            },
            &rushdino_context::AnchorExtractor::default(),
        )
        .await?;
        sqlx::query("UPDATE group_chats SET updated_at=? WHERE id=?")
            .bind(&timestamp)
            .bind(&group)
            .execute(&mut *tx)
            .await?;
        // Only wake explicitly @mentioned teammates; unmentioned answers never bounce back.
        let to = named(&mut tx, &group, answer, &bot).await?.members;
        if !to.is_empty() {
            let mut count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM group_wakes WHERE group_id=? AND root_operator_id=? AND cancelled=0",
            )
            .bind(&group)
            .bind(&root)
            .fetch_one(&mut *tx)
            .await?;
            for mate in to {
                if count >= MAX_BOT_CHAIN_WAKES {
                    break;
                }
                if wake_bot(&mut tx, &group, &mate, &post, &root).await? {
                    count += 1;
                    woke = true;
                }
            }
        }
    }
    tx.commit().await?;
    if woke {
        store.notify_pending();
    }
    Ok(())
}

/// Cancels every pending or running wake in the group. Returns the active run IDs to abort.
pub(super) async fn stop(store: &AgentMessageStore, group: &str) -> Result<Vec<String>> {
    let mut tx = store.pool().begin_with("BEGIN IMMEDIATE").await?;
    // Cards handed over from the board work in the same chat.
    let deliveries = "SELECT message_id FROM group_wakes WHERE group_id=?1 AND cancelled=0 \
                      UNION SELECT id FROM bot_messages WHERE root_chat_conversation_id LIKE 'group:'||?1||':%'";
    let runs = sqlx::query(&format!(
        "SELECT r.run_id FROM peer_inbox_runs r JOIN bot_messages a ON a.id=r.message_id \
         WHERE a.state='processing' AND a.id IN ({deliveries})"
    ))
    .bind(group)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| row.get("run_id"))
    .collect();
    sqlx::query(&format!(
        "UPDATE bot_messages SET state='failed',read=1,failure_reason=?2 \
         WHERE state IN ('pending','processing') AND id IN ({deliveries})"
    ))
    .bind(group)
    .bind(STOPPED)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE group_wakes SET cancelled=1 WHERE group_id=?1 AND cancelled=0")
        .bind(group)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::{CreateGroup, Groups, PostMessage, UpdateGroup};

    #[tokio::test]
    async fn wake_posts_once_hands_off_and_respects_removal() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let alice = Uuid::new_v4().to_string();
        let bob = Uuid::new_v4().to_string();
        for (id, slug) in [(&alice, "alice"), (&bob, "bob")] {
            sqlx::query("INSERT INTO bots(id,slug,display_name) VALUES(?,?,?)")
                .bind(id)
                .bind(slug)
                .bind(slug)
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let groups = Groups::new(store.clone());
        let group = groups
            .create(
                "operator",
                CreateGroup {
                    title: "Test".into(),
                    members: vec![alice.clone(), bob.clone()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let post = groups
            .post(
                "operator",
                &group.id,
                PostMessage {
                    body: "@alice please help".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let wake: String =
            sqlx::query_scalar("SELECT message_id FROM group_wakes WHERE group_message_id=?")
                .bind(&post.id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        let group_input = turn_input(&pool, &wake).await.unwrap().unwrap();
        assert_eq!(
            group_input.conversation_id,
            conversation_id(&group.id, &alice)
        );
        assert!(group_input.prompt.contains("@alice please help"));
        assert!(
            group_input.prompt.contains("teammates @bob, @main."),
            "{}",
            group_input.prompt
        );
        assert!(
            group_input.prompt.contains("Group lead: @main."),
            "{}",
            group_input.prompt
        );
        assert!(
            group_input.prompt.contains(&format!("(member ID {alice})")),
            "{}",
            group_input.prompt
        );
        assert!(
            !group_input.prompt.contains("The chat so far"),
            "history must be ephemeral: {}",
            group_input.prompt
        );
        assert_eq!(group_input.ephemeral_context.is_ephemeral, Some(true));
        assert!(group_input
            .ephemeral_context
            .content
            .contains("The chat so far"));
        after_turn(&store, &wake, "@bob please review")
            .await
            .unwrap();
        after_turn(&store, &wake, "duplicate").await.unwrap();
        let view = groups.get("operator", &group.id, None, 20).await.unwrap();
        assert_eq!(view.messages.len(), 2);
        let next: String = sqlx::query_scalar("SELECT message_id FROM group_wakes WHERE bot_id=?")
            .bind(&bob)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        groups
            .update(
                "operator",
                &group.id,
                UpdateGroup {
                    remove: vec![bob.clone()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        groups
            .update(
                "operator",
                &group.id,
                UpdateGroup {
                    add: vec![bob],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(turn_input(&pool, &next).await.unwrap().is_none());
        after_turn(&store, &next, "should not be posted")
            .await
            .unwrap();
        assert_eq!(
            groups
                .get("operator", &group.id, None, 20)
                .await
                .unwrap()
                .messages
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn bot_mention_chain_is_capped_and_stop_cancels_pending_wakes() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let alice = Uuid::new_v4().to_string();
        let bob = Uuid::new_v4().to_string();
        for (id, slug) in [(&alice, "alice"), (&bob, "bob")] {
            sqlx::query("INSERT INTO bots(id,slug,display_name) VALUES(?,?,?)")
                .bind(id)
                .bind(slug)
                .bind(slug)
                .execute(pool.as_ref())
                .await
                .unwrap();
        }
        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let groups = Groups::new(store.clone());
        let group = groups
            .create(
                "operator",
                CreateGroup {
                    title: "Loop guard".into(),
                    members: vec![alice.clone(), bob.clone()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let post = groups
            .post(
                "operator",
                &group.id,
                PostMessage {
                    body: "@alice start".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut current: String =
            sqlx::query_scalar("SELECT message_id FROM group_wakes WHERE group_message_id=?")
                .bind(&post.id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        for i in 1..=(MAX_BOT_CHAIN_WAKES + 2) {
            let next_slug = if i % 2 == 1 { "bob" } else { "alice" };
            after_turn(&store, &current, &format!("@{next_slug} turn {i}"))
                .await
                .unwrap();
            let pending: Option<String> = sqlx::query_scalar(
                "SELECT w.message_id FROM group_wakes w JOIN bot_messages a ON a.id=w.message_id \
                 WHERE w.group_id=? AND w.cancelled=0 AND a.state='pending' ORDER BY w.rowid DESC LIMIT 1",
            )
            .bind(&group.id)
            .fetch_optional(pool.as_ref())
            .await
            .unwrap();
            match pending {
                Some(id) => current = id,
                None => break,
            }
        }
        let total_wakes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM group_wakes WHERE group_id=? AND root_operator_id=?",
        )
        .bind(&group.id)
        .bind(&post.id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(total_wakes, MAX_BOT_CHAIN_WAKES);

        // Start a new message and stop it before the bot runs.
        let second = groups
            .post(
                "operator",
                &group.id,
                PostMessage {
                    body: "@bob please stop me".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(second.deliveries.len(), 1);
        assert!(groups
            .get("operator", &group.id, None, 10)
            .await
            .unwrap()
            .round
            .is_some());
        groups.stop(&group.id).await.unwrap();
        assert!(groups
            .get("operator", &group.id, None, 10)
            .await
            .unwrap()
            .round
            .is_none());
        let cancelled: i64 =
            sqlx::query_scalar("SELECT cancelled FROM group_wakes WHERE group_message_id=?")
                .bind(&second.id)
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(cancelled, 1);
    }
}
