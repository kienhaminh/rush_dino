//! Group turns on the ordinary inbox queue: whom a post names, what a woken bot reads, and what
//! its answer does.
use std::sync::Arc;

use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    AppError, Result,
};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use super::{
    hearing::clip,
    parts,
    rounds::{self, Phase, MAX_TURNS},
};
use crate::{agent_message_store::AgentMessageStore, runtime_context::OperatorMessage};

pub const GROUP_SENDER: &str = "system:group";
const NO_REPLY: &str = "[NO_REPLY]";
/// Messages of the chat a turn reads.
const HISTORY: i64 = 20;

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

/// The bots a new post is for: those it names, else the bot it replies to. `None` is the
/// whole group.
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

/// None means the bot was removed or the wake no longer exists and must be skipped.
pub async fn turn_input(pool: &SqlitePool, message: &str) -> Result<Option<(String, String)>> {
    let mut conn = pool.acquire().await?;
    let row = sqlx::query(
        "SELECT w.group_id,w.bot_id,w.phase,w.task_id,w.root_operator_id,b.slug,b.description,g.title,g.space_id, \
           s.name AS space_name,p.id AS post,p.body,p.parent_id,p.author,ab.slug AS author_slug,g.lead,lb.slug AS lead_slug \
         FROM group_wakes w \
         JOIN agent_messages a ON a.id=w.message_id \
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
    let round: String = row.get("root_operator_id");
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
    let task: Option<String> = row.get("task_id");
    let ask = ask(
        &mut conn,
        message,
        Phase::parse(row.get("phase")),
        &round,
        &bot,
        task.as_deref(),
    )
    .await?;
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
    let input = format!(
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
        ask = ask,
        NO_REPLY = NO_REPLY,
        parts = parts_block(&mut conn, &round, &bot).await?,
        absent = absent(&mut conn, &round).await?,
        author = author,
        body = clip(&row.get::<String, _>("body"), 8000),
        parent = parent,
        history = history,
    );
    Ok(Some((conversation_id(&group, &bot), input)))
}

fn speaker(slug: Option<String>, author: &str) -> String {
    match slug {
        Some(slug) => format!("@{slug}"),
        None if is_group_sender(author) => "(group)".to_owned(),
        None => author.to_owned(),
    }
}

/// What this wake asks of the bot.
async fn ask(
    conn: &mut SqliteConnection,
    message: &str,
    phase: Phase,
    round: &str,
    bot: &str,
    task: Option<&str>,
) -> Result<String> {
    Ok(match phase {
        Phase::Take => {
            let next: Vec<String> = sqlx::query_scalar(
                "SELECT '@'||b.slug FROM group_speakers s JOIN bots b ON b.id=s.bot_id \
                 WHERE s.round_id=? AND s.bot_id<>? ORDER BY s.position",
            )
            .bind(round)
            .bind(bot)
            .fetch_all(conn)
            .await?;
            let next = if next.is_empty() {
                "Nobody speaks after you.".to_owned()
            } else {
                format!("After you: {}.", next.join(", "))
            };
            format!(chat_prompt!(group.take), next = next, NO_REPLY = NO_REPLY)
        }
        Phase::Reply => format!(chat_prompt!(group.reply), NO_REPLY = NO_REPLY),
        Phase::Note => format!(chat_prompt!(group.note), NO_REPLY = NO_REPLY),
        Phase::Work => {
            let row = sqlx::query("SELECT title,description FROM bot_tasks WHERE id=?")
                .bind(task)
                .fetch_optional(&mut *conn)
                .await?;
            let Some(row) = row else {
                return Ok(format!(chat_prompt!(group.reply), NO_REPLY = NO_REPLY));
            };
            let earlier: Vec<String> = sqlx::query_scalar(
                "SELECT body FROM bot_task_notes WHERE task_id=? ORDER BY created_at DESC,rowid DESC LIMIT 4",
            )
            .bind(task)
            .fetch_all(&mut *conn)
            .await?;
            let last = if rounds::closes(conn, message).await? {
                chat_prompt!(group.work_last)
            } else {
                ""
            };
            let earlier = if earlier.is_empty() {
                String::new()
            } else {
                format!(
                    chat_prompt!(group.work_earlier),
                    earlier.into_iter().rev().collect::<Vec<_>>().join("\n- ")
                )
            };
            format!(
                chat_prompt!(group.work),
                title = row.get::<String, _>("title"),
                id = task.unwrap_or_default(),
                description = row.get::<String, _>("description"),
                earlier = earlier,
                last = last,
            )
            .replace("\n\n\n", "\n\n")
            .trim_end()
            .to_owned()
        }
        Phase::Lead => chat_prompt!(group.lead).to_owned(),
        Phase::Close => chat_prompt!(group.close).to_owned(),
        Phase::Pause => format!(chat_prompt!(group.pause), turns = MAX_TURNS),
    })
}

/// The parts taken so far, one line each.
async fn parts_block(conn: &mut SqliteConnection, round: &str, bot: &str) -> Result<String> {
    let parts = parts::list(conn, round).await?;
    if parts.is_empty() {
        return Ok("none yet".into());
    }
    Ok(parts
        .iter()
        .map(|part| {
            let owner = match (&part.owner, &part.owner_slug) {
                (Some(owner), _) if owner == bot => "you".to_owned(),
                (_, Some(slug)) => format!("@{slug}"),
                _ => "nobody".to_owned(),
            };
            let status = match part.status.as_str() {
                "completed" => {
                    let result = part.result.as_ref();
                    let result = result.map_or_else(String::new, |result| format!(": {result}"));
                    let checked = part.checked.as_deref().unwrap_or("its owner does not say");
                    format!("done{result} (checked: {checked})")
                }
                "needs_you" => "waits for the operator".to_owned(),
                "in_progress" => "under way".to_owned(),
                _ if part.after.is_empty() => "about to start".to_owned(),
                _ => format!("waits for \"{}\"", part.after.join("\", \"")),
            };
            format!("\n- \"{}\" ({}): {owner}, {status}", part.title, part.id)
        })
        .collect())
}

/// The bots whose last turn on this message failed for good: nobody heard them, and only the app's
/// note under the message says so.
async fn absent(conn: &mut SqliteConnection, round: &str) -> Result<String> {
    let failed: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT b.slug,a.failure_reason FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
         JOIN bots b ON b.id=w.bot_id \
         WHERE a.state='failed' AND w.cancelled=0 AND w.rowid=(SELECT MAX(l.rowid) FROM group_wakes l \
           WHERE l.root_operator_id=?1 AND l.bot_id=w.bot_id) ORDER BY w.rowid",
    )
    .bind(round)
    .fetch_all(conn)
    .await?;
    Ok(failed
        .iter()
        .map(|(slug, reason)| {
            let reason = clip(reason.as_deref().unwrap_or("it stopped"), 200);
            format!("\nCould not take part: @{slug} ({reason})")
        })
        .collect())
}

/// Hands a running turn what was written to its bot in the meantime, so the work goes on with it
/// instead of starting another turn after this one. `ending` is the turn's last look: only the
/// operator's words are worth another round of it, and a teammate's wait for a turn of their own.
pub(crate) async fn absorb(
    pool: &Arc<SqlitePool>,
    conversation: &str,
    run: &str,
    ending: bool,
) -> Result<()> {
    let queued = "SELECT w.message_id,p.id,p.author='operator' FROM group_wakes w \
         JOIN agent_messages a ON a.id=w.message_id JOIN group_messages p ON p.id=w.group_message_id \
         WHERE 'group:'||w.group_id||':'||w.bot_id=? AND w.phase IN ('note','reply') AND w.cancelled=0 \
           AND a.state='pending' AND (p.author='operator' OR NOT ?) ORDER BY p.seq";
    // Read first: most rounds of a turn find nothing, and need no writer lock.
    let waiting: Vec<(String, String, bool)> = sqlx::query_as(queued)
        .bind(conversation)
        .bind(ending)
        .fetch_all(pool.as_ref())
        .await?;
    if waiting.is_empty() {
        return Ok(());
    }
    let transcript = crate::conversation::ConversationManager::new(pool.clone());
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let waiting: Vec<(String, String, bool)> = sqlx::query_as(queued)
        .bind(conversation)
        .bind(ending)
        .fetch_all(&mut *tx)
        .await?;
    let mut heard = false;
    for (wake, post, operator) in waiting {
        // The first of the teammates' wakes brings all they said since.
        let body = if operator {
            sqlx::query_scalar("SELECT body FROM group_messages WHERE id=?")
                .bind(&post)
                .fetch_one(&mut *tx)
                .await?
        } else if heard {
            None
        } else {
            heard = true;
            Some(said_since(&mut tx, &wake, &post).await?)
        };
        sqlx::query("UPDATE agent_messages SET state='processed',read=1 WHERE id=?")
            .bind(&wake)
            .execute(&mut *tx)
            .await?;
        // The turn it would have started is not taken.
        sqlx::query(
            "UPDATE group_rounds SET turns=MAX(turns-1,0) \
             WHERE id=(SELECT root_operator_id FROM group_wakes WHERE message_id=?)",
        )
        .bind(&wake)
        .execute(&mut *tx)
        .await?;
        let Some(body) = body else { continue };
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
    }
    tx.commit().await?;
    Ok(())
}

/// What teammates said in the group from this post on, for the bot this wake is for.
async fn said_since(conn: &mut SqliteConnection, wake: &str, post: &str) -> Result<String> {
    let said: Vec<(String, String)> = sqlx::query_as(
        "SELECT b.slug,p.body FROM group_messages p JOIN bots b ON b.id=p.author \
         JOIN group_wakes w ON w.message_id=?1 AND w.group_id=p.group_id AND w.bot_id<>p.author \
         WHERE p.seq>=(SELECT seq FROM group_messages WHERE id=?2) ORDER BY p.seq",
    )
    .bind(wake)
    .bind(post)
    .fetch_all(conn)
    .await?;
    let said: Vec<String> = said
        .iter()
        .map(|(slug, body)| format!("@{slug}: {}", clip(body, 4000)))
        .collect();
    Ok(chat_prompt!(group.heard).replace("{messages}", &said.join("\n\n")))
}

/// Whether a message of a running turn is what its teammates said, which is never the
/// operator's word. Only [`absorb`] writes these.
pub(crate) fn is_from_teammates(message: &str) -> bool {
    chat_prompt!(group.heard)
        .split("{messages}")
        .next()
        .is_some_and(|opening| message.starts_with(opening))
}

/// What the operator wrote in the round a bot is taking a turn in, in their own words. The
/// newest goes by `request`, the ID the bot reads.
pub(crate) async fn operator_words(
    pool: &SqlitePool,
    conversation: &str,
    request: &str,
) -> Result<Vec<OperatorMessage>> {
    let posts: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id,body,created_at FROM group_messages WHERE author='operator' AND root_operator_id=( \
           SELECT w.root_operator_id FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id \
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
    sqlx::query("UPDATE agent_messages SET state='failed',failure_reason='group membership changed' WHERE id=? AND state IN ('pending','processing')").bind(message).execute(store.pool().as_ref()).await?;
    rounds::after_failure(store, message, false).await
}

/// The post a turn was started for, and those it took in while it ran.
async fn heard_in(
    conn: &mut SqliteConnection,
    message: &str,
    asked_in: &str,
) -> Result<Vec<String>> {
    let mut posts = vec![asked_in.to_owned()];
    posts.extend(
        sqlx::query_scalar::<_, String>(
            "SELECT w.group_message_id FROM peer_inbox_runs r JOIN run_steering s ON s.run_id=r.run_id \
             JOIN group_wakes w ON w.message_id=s.request_id WHERE r.message_id=? ORDER BY s.sequence",
        )
        .bind(message)
        .fetch_all(conn)
        .await?,
    );
    Ok(posts)
}

/// Posts a finished turn's answer, settles the bot's part and starts what comes next.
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
    let row = sqlx::query("SELECT w.group_id,w.group_message_id,w.bot_id,w.root_operator_id FROM group_wakes w JOIN agent_messages a ON a.id=w.message_id JOIN group_members m ON m.group_id=w.group_id AND m.bot_id=w.bot_id WHERE w.message_id=? AND w.cancelled=0 AND a.state IN ('pending','processing')")
        .bind(message).fetch_optional(&mut *tx).await?;
    let Some(row) = row else {
        return Ok(());
    };
    let group: String = row.get("group_id");
    let asked_in: String = row.get("group_message_id");
    let bot: String = row.get("bot_id");
    let root: String = row.get("root_operator_id");
    sqlx::query("UPDATE agent_messages SET state='processed',failure_reason=NULL WHERE id=?")
        .bind(message)
        .execute(&mut *tx)
        .await?;
    // Silence and repeated answers acknowledge the delivery without another post.
    let silent = answer == NO_REPLY || sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=? AND root_operator_id=? AND author=? AND body=?)",
    ).bind(&group).bind(&root).bind(&bot).bind(answer).fetch_one(&mut *tx).await?;
    let mut to = Vec::new();
    let mut asked_operator = false;
    let mut asked_team = false;
    let post = Uuid::new_v4().to_string();
    if !silent {
        sqlx::query("INSERT INTO group_messages(id,group_id,seq,author,body,parent_id,root_operator_id,wake_message_id,created_at) SELECT ?,?,COALESCE(MAX(seq),0)+1,?,?,?,?,?,? FROM group_messages WHERE group_id=?")
            .bind(&post).bind(&group).bind(&bot).bind(answer).bind(&asked_in).bind(&root).bind(message).bind(chrono::Utc::now().to_rfc3339()).bind(&group).execute(&mut *tx).await?;
        let named = named(&mut tx, &group, answer, &bot).await?;
        asked_operator = named.operator;
        asked_team = !named.members.is_empty();
        to = named.members;
        if !asked_team && !asked_operator {
            // An answer goes back to the teammate who asked, while it still has work to do. What
            // the lead sent back at the end comes to it when it looks at the whole again.
            for post in heard_in(&mut tx, message, &asked_in).await? {
                if let Some(asker) = author_of(&mut tx, &group, &post, &bot).await? {
                    if !to.contains(&asker)
                        && !parts::is_finished(&mut tx, &root, &asker).await?
                        && !rounds::was_last_word(&mut tx, &post).await?
                    {
                        to.push(asker);
                    }
                }
            }
        }
        sqlx::query("UPDATE group_chats SET updated_at=? WHERE id=?")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(&group)
            .execute(&mut *tx)
            .await?;
    }
    parts::settle(
        &mut tx,
        &root,
        &bot,
        message,
        asked_operator,
        asked_team,
        (!silent).then_some(answer),
    )
    .await?;
    if let Some(mut round) = rounds::by_id(&mut tx, &root).await? {
        if round.state == "open" {
            rounds::call_on(&mut tx, &mut round, &post, &bot, &to).await?;
        }
        rounds::advance(&mut tx, &round.id).await?;
    }
    tx.commit().await?;
    store.notify_pending();
    Ok(())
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
        let (conversation, input) = turn_input(&pool, &wake).await.unwrap().unwrap();
        assert_eq!(conversation, conversation_id(&group.id, &alice));
        assert!(input.contains("@alice please help"));
        assert!(input.contains("teammates @bob, @main."), "{input}");
        assert!(input.contains("Group lead: @main."), "{input}");
        assert!(input.contains(&format!("(member ID {alice})")), "{input}");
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
}
