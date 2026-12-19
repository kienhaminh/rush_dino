//! Durable group deliveries on the ordinary inbox queue.
use rushdino_common::{chat_prompt, AppError, Result};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::agent_message_store::{
    insert_structured, AgentMessageState, AgentMessageStore, SendMessageOptions,
};

pub const GROUP_SENDER: &str = "system:group";
const MAX_WAKES: i64 = 12;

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

// Bound the cost of a general invitation. For larger groups prefer matching
// expertise, rotating equally relevant members as the conversation progresses.
const OPEN_INVITES: usize = 4;
const NO_REPLY: &str = "[NO_REPLY]";

fn terms(text: &str) -> std::collections::HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_lowercase)
        .collect()
}

pub(super) async fn recipients(
    conn: &mut SqliteConnection,
    group: &str,
    body: &str,
    author: &str,
    parent: Option<&str>,
) -> Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT b.id, b.slug, COALESCE(b.display_name, '') AS display_name, b.description, b.claim_tags, COALESCE(b.rules, '') AS rules, \
                g.lead, b.is_main OR b.inbox_enabled AS available \
         FROM group_members m \
         JOIN group_chats g ON g.id = m.group_id \
         JOIN bots b ON b.id = m.bot_id \
         WHERE m.group_id = ? \
         ORDER BY b.slug",
    )
    .bind(group)
    .fetch_all(&mut *conn)
    .await?;
    let mentions: Vec<_> = body
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '@'))
        .filter_map(|word| word.strip_prefix('@'))
        .filter(|name| !name.is_empty())
        .collect();
    let mut members = Vec::new();
    let mut addressed = Vec::new();
    let mut targeted = mentions
        .iter()
        .any(|name| name.eq_ignore_ascii_case("operator"));
    for row in rows {
        let id: String = row.get("id");
        let slug: String = row.get("slug");
        if mentions
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&slug) || name.eq_ignore_ascii_case(&id))
        {
            targeted = true;
            if id != author {
                addressed.push(id);
            }
        } else if id != author {
            members.push((id, slug, row));
        }
    }
    if targeted {
        return Ok(addressed);
    }
    if let Some(parent) = parent {
        let recipient: String =
            sqlx::query_scalar("SELECT author FROM group_messages WHERE id=? AND group_id=?")
                .bind(parent)
                .bind(group)
                .fetch_one(&mut *conn)
                .await?;
        return Ok(members
            .into_iter()
            .filter_map(|(id, _, _)| (id == recipient).then_some(id))
            .collect());
    }
    members.retain(|(_, _, row)| row.get::<bool, _>("available"));
    if members.len() > OPEN_INVITES {
        let lead_pos = members.iter().position(|(id, _, row)| {
            let lead_id: String = row.get("lead");
            *id == lead_id && row.get::<bool, _>("available")
        });
        let lead = lead_pos.map(|pos| members.remove(pos).0);
        let mut out = Vec::with_capacity(OPEN_INVITES);
        if let Some(lead_id) = lead {
            out.push(lead_id);
        }
        if !members.is_empty() {
            let seq: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(seq),0) FROM group_messages WHERE group_id=?",
            )
            .bind(group)
            .fetch_one(&mut *conn)
            .await?;
            let offset = seq as usize % members.len();
            members.rotate_left(offset);
            let query = terms(body);
            members.sort_by_cached_key(|(_, slug, row)| {
                let display_name: String = row.get("display_name");
                let description: String = row.get("description");
                let tags = row
                    .get::<Option<String>, _>("claim_tags")
                    .unwrap_or_default();
                let rules: String = row.get("rules");
                let profile = terms(&format!(
                    "{slug} {display_name} {description} {tags} {rules}"
                ));
                std::cmp::Reverse(query.intersection(&profile).count())
            });
        }
        let remaining_slots = OPEN_INVITES - out.len();
        out.extend(
            members
                .into_iter()
                .take(remaining_slots)
                .map(|(id, _, _)| id),
        );
        return Ok(out);
    }
    Ok(members
        .into_iter()
        .take(OPEN_INVITES)
        .map(|(id, _, _)| id)
        .collect())
}

pub(super) async fn enqueue(
    conn: &mut SqliteConnection,
    group: &str,
    post: &str,
    root: &str,
    recipients: &[String],
) -> Result<()> {
    let mut count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM group_wakes WHERE group_id=? AND root_operator_id=?",
    )
    .bind(group)
    .bind(root)
    .fetch_one(&mut *conn)
    .await?;
    for bot in recipients {
        if count >= MAX_WAKES {
            break;
        }
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM group_members WHERE group_id=? AND bot_id=?)",
        )
        .bind(group)
        .bind(bot)
        .fetch_one(&mut *conn)
        .await?;
        if !member {
            continue;
        }
        let id = Uuid::new_v4().to_string();
        insert_structured(
            conn,
            SendMessageOptions {
                id: Some(id.clone()),
                from: GROUP_SENDER.into(),
                to: bot.clone(),
                content: "A group has a new message for you.".into(),
                state: AgentMessageState::Pending,
                kind: Some("group".into()),
                source_conversation_id: Some(format!("group:{group}")),
                ..Default::default()
            },
        )
        .await?;
        let available: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bots WHERE id=? AND (is_main=1 OR inbox_enabled=1))",
        )
        .bind(bot)
        .fetch_one(&mut *conn)
        .await?;
        if !available {
            sqlx::query("UPDATE agent_messages SET state='failed',failure_reason='bot inbox is disabled' WHERE id=?")
                .bind(&id).execute(&mut *conn).await?;
        }
        let wake_ts = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO group_wakes(message_id,group_id,group_message_id,bot_id,root_operator_id,created_at) VALUES(?,?,?,?,?,?)")
            .bind(&id).bind(group).bind(post).bind(bot).bind(root).bind(&wake_ts).execute(&mut *conn).await?;
        rushdino_context::link_wake_origin_in(
            conn,
            &rushdino_context::msg_node_id(&id),
            "woke_from",
            &rushdino_context::gmsg_node_id(post),
            &wake_ts,
        )
        .await?;
        count += 1;
    }
    Ok(())
}

/// None means the bot was removed or the wake no longer exists and must be skipped.
pub async fn turn_input(pool: &SqlitePool, message: &str) -> Result<Option<(String, String)>> {
    let row = sqlx::query(
        "SELECT w.group_id,w.bot_id,b.description,g.title,g.space_id,s.name AS space_name,p.author,p.body,p.parent_id,g.lead AS lead_id,lb.slug AS lead_slug \
         FROM group_wakes w \
         JOIN agent_messages a ON a.id=w.message_id \
         JOIN bots b ON b.id=w.bot_id \
         JOIN group_chats g ON g.id=w.group_id \
         LEFT JOIN bots lb ON lb.id=g.lead \
         JOIN group_messages p ON p.id=w.group_message_id \
         JOIN group_members m ON m.group_id=w.group_id AND m.bot_id=w.bot_id \
         LEFT JOIN spaces s ON s.id=g.space_id \
         WHERE w.message_id=? AND w.cancelled=0 AND a.state IN ('pending','processing')",
    )
    .bind(message)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let group: String = row.get("group_id");
    let bot: String = row.get("bot_id");
    let title: String = row.get("title");
    let lead_id: String = row.get("lead_id");
    let lead_slug: String = row
        .try_get::<Option<String>, _>("lead_slug")?
        .unwrap_or_else(|| lead_id.clone());
    let lead = if bot == lead_id {
        format!("@{lead_slug} (you are the lead)")
    } else {
        format!("@{lead_slug}")
    };
    let role = clip(&row.get::<String, _>("description"), 500);
    let target = format!(
        "{}: {}",
        row.get::<String, _>("author"),
        clip(&row.get::<String, _>("body"), 8000)
    );
    let parent: Option<String> = row.get("parent_id");
    let parent_text: Option<String> = if let Some(parent) = parent {
        sqlx::query_scalar("SELECT body FROM group_messages WHERE id=? AND group_id=?")
            .bind(parent)
            .bind(&group)
            .fetch_optional(pool)
            .await?
    } else {
        None
    };
    let rows = sqlx::query("SELECT author,body FROM (SELECT author,body,seq FROM group_messages WHERE group_id=? ORDER BY seq DESC LIMIT 12) ORDER BY seq")
        .bind(&group).fetch_all(pool).await?;
    let history = rows
        .iter()
        .map(|r| {
            format!(
                "{}: {}",
                r.get::<String, _>("author"),
                clip(&r.get::<String, _>("body"), 600)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let members = sqlx::query("SELECT b.slug,b.id FROM group_members m JOIN bots b ON b.id=m.bot_id WHERE m.group_id=? ORDER BY b.slug").bind(&group).fetch_all(pool).await?
        .iter().map(|r| format!("@{} ({})",r.get::<String,_>("slug"),r.get::<String,_>("id"))).collect::<Vec<_>>().join(", ");
    let space: Option<String> = row.get("space_id");
    let space_name: Option<String> = row.get("space_name");
    let space = space
        .map(|id| {
            format!(
                chat_prompt!(group.space),
                space_name.unwrap_or_default(),
                id = id
            )
        })
        .unwrap_or_else(|| "No linked Space.".into());
    let parent = parent_text
        .map(|text| format!("\nReplying to: {}", clip(&text, 2000)))
        .unwrap_or_default();
    let input = format!(
        chat_prompt!(group.message),
        title = title,
        lead = lead,
        members = members,
        bot = bot,
        role = role,
        space = space,
        NO_REPLY = NO_REPLY,
        target = target,
        parent = parent,
        history = history
    );
    Ok(Some((conversation_id(&group, &bot), input)))
}

fn clip(text: &str, limit: usize) -> String {
    let clipped: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        format!("{clipped}…")
    } else {
        clipped
    }
}

pub async fn skip(store: &AgentMessageStore, message: &str) -> Result<()> {
    sqlx::query("UPDATE agent_messages SET state='failed',failure_reason='group membership changed' WHERE id=? AND state IN ('pending','processing')").bind(message).execute(store.pool().as_ref()).await?;
    Ok(())
}

pub async fn after_turn(store: &AgentMessageStore, message: &str, response: &str) -> Result<()> {
    if response.trim().is_empty() {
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
        tx.commit().await?;
        return Ok(());
    };
    let group: String = row.get("group_id");
    let parent: String = row.get("group_message_id");
    let bot: String = row.get("bot_id");
    let root: String = row.get("root_operator_id");
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM group_messages WHERE wake_message_id=?)",
    )
    .bind(message)
    .fetch_one(&mut *tx)
    .await?
    {
        tx.commit().await?;
        return Ok(());
    }
    // Silence and repeated answers both acknowledge delivery without another post.
    if response.trim() == NO_REPLY || sqlx::query_scalar::<_,bool>(
        "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=? AND root_operator_id=? AND author=? AND body=?)",
    ).bind(&group).bind(&root).bind(&bot).bind(response.trim()).fetch_one(&mut *tx).await? {
        sqlx::query("UPDATE agent_messages SET state='processed',failure_reason=NULL WHERE id=?")
            .bind(message).execute(&mut *tx).await?;
        tx.commit().await?;
        return Ok(());
    }
    let post = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO group_messages(id,group_id,seq,author,body,parent_id,root_operator_id,wake_message_id,created_at) SELECT ?,?,COALESCE(MAX(seq),0)+1,?,?,?,?,?,? FROM group_messages WHERE group_id=?")
        .bind(&post).bind(&group).bind(&bot).bind(response.trim()).bind(&parent).bind(&root).bind(message).bind(chrono::Utc::now().to_rfc3339()).bind(&group).execute(&mut *tx).await?;
    let targets = recipients(&mut tx, &group, response, &bot, Some(&parent)).await?;
    enqueue(&mut tx, &group, &post, &root, &targets).await?;
    sqlx::query("UPDATE group_chats SET updated_at=? WHERE id=?")
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(&group)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE agent_messages SET state='processed',failure_reason=NULL WHERE id=? AND state IN ('pending','processing')").bind(message).execute(&mut *tx).await?;
    tx.commit().await?;
    store.notify_pending();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::{CreateGroup, Groups, PostMessage, UpdateGroup};
    use std::sync::Arc;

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
        assert!(input.contains("@bob"));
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
    async fn turn_input_names_group_lead_and_large_group_recipients_always_include_lead() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let lead = Uuid::new_v4().to_string();
        let bots: Vec<(String, String, &str, &str, &str)> = vec![
            (
                lead.clone(),
                "leader".into(),
                "Coordinator",
                "Coordinates",
                "coordinate",
            ),
            (
                Uuid::new_v4().to_string(),
                "alpha".into(),
                "Alpha Bot",
                "Backend",
                "rust,sql",
            ),
            (
                Uuid::new_v4().to_string(),
                "beta".into(),
                "Beta Bot",
                "Frontend",
                "css,react",
            ),
            (
                Uuid::new_v4().to_string(),
                "gamma".into(),
                "Gamma Bot",
                "Security",
                "auth,audit",
            ),
            (
                Uuid::new_v4().to_string(),
                "delta".into(),
                "Delta Bot",
                "Docs",
                "write,markdown",
            ),
            (
                Uuid::new_v4().to_string(),
                "epsilon".into(),
                "Epsilon Bot",
                "QA",
                "test,verify",
            ),
        ];
        for (id, slug, display_name, desc, rules) in &bots {
            sqlx::query(
                "INSERT INTO bots(id,slug,display_name,description,rules,inbox_enabled) VALUES(?,?,?,?,?,1)",
            )
            .bind(id)
            .bind(slug)
            .bind(display_name)
            .bind(desc)
            .bind(rules)
            .execute(pool.as_ref())
            .await
            .unwrap();
        }
        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let groups = Groups::new(store);
        let group = groups
            .create(
                "operator",
                CreateGroup {
                    title: "Large Team".into(),
                    lead: lead.clone(),
                    members: bots.iter().map(|(id, ..)| id.clone()).collect(),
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
                    body: "We need rust sql and test verify".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let woken: Vec<(String, String)> =
            sqlx::query_as("SELECT bot_id, message_id FROM group_wakes WHERE group_message_id=?")
                .bind(&post.id)
                .fetch_all(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(woken.len(), OPEN_INVITES);
        assert!(
            woken.iter().any(|(bot_id, _)| bot_id == &lead),
            "available group lead must be invited in large groups"
        );
        let lead_wake = &woken.iter().find(|(bot_id, _)| bot_id == &lead).unwrap().1;
        let (_, lead_input) = turn_input(&pool, lead_wake).await.unwrap().unwrap();
        assert!(lead_input.contains("Group lead: @leader (you are the lead)"));

        let peer_wake = &woken.iter().find(|(bot_id, _)| bot_id != &lead).unwrap().1;
        let (_, peer_input) = turn_input(&pool, peer_wake).await.unwrap().unwrap();
        assert!(peer_input.contains("Group lead: @leader."));
    }
}
