//! Durable, silent notes. A note never schedules a recipient.
use rushdino_common::{chat_prompt, AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{caller::TurnAuthority, runtime_context::ToolExecutionContext};

pub mod bot_access;

/// Resolve the conversation from runtime admission, not from tool arguments.
pub async fn trusted_chat(pool: &SqlitePool, ctx: &ToolExecutionContext) -> Result<Option<String>> {
    if ctx.turn == TurnAuthority::Background
        || crate::channel_turn::channel_of_context(ctx).is_some()
    {
        return Ok(None);
    }
    if let Some(id) = &ctx.operator_chat_id {
        return Ok(Some(id.clone()));
    }
    if ctx.turn == TurnAuthority::Main
        || (ctx.is_workspace_fenced() && ctx.action_request.is_some())
    {
        return Ok(ctx.conversation_id.clone());
    }
    // Every bot in a file's chat reads what is attached to that file.
    if let Some(group) = ctx
        .conversation_id
        .as_deref()
        .and_then(crate::groups::wakes::group_of_conversation)
    {
        return Ok(
            sqlx::query_scalar("SELECT conversation_id FROM space_files WHERE group_id=?")
                .bind(group)
                .fetch_optional(pool)
                .await?,
        );
    }
    if ctx.is_main() {
        if let Some(chat) = ctx.conversation_id.as_deref() {
            let is_space_file_chat: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_files WHERE conversation_id = ?)",
            )
            .bind(chat)
            .fetch_one(pool)
            .await?;
            if is_space_file_chat {
                return Ok(Some(chat.to_owned()));
            }
        }
    }
    let (Some(run), Some(root)) = (&ctx.root_run_id, &ctx.root_chat) else {
        return Ok(None);
    };
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=? AND conversation_id=?)",
    )
    .bind(run)
    .bind(&root.conversation_id)
    .fetch_one(pool)
    .await?;
    Ok(valid.then(|| root.conversation_id.clone()))
}

/// Explicit grants authorize exactly one source for one actor in one destination chat.
pub async fn can_read_granted_source(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    source_id: &str,
) -> Result<bool> {
    if let Some(channel) = crate::channel_turn::channel_of_context(ctx) {
        let Some(receipt) = ctx
            .channel_receipt_id
            .as_deref()
            .filter(|_| ctx.turn != TurnAuthority::Background && ctx.delegation_depth == 0)
        else {
            return Ok(false);
        };
        return Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_handoff_source_grants g
            JOIN context_sources src ON src.id=g.source_id AND src.ready=1
            JOIN channels c ON c.conversation_id=g.target_conversation AND c.state='active'
            JOIN channel_seats seat ON seat.channel_id=c.id AND seat.bot_id=g.recipient_agent AND seat.role IN ('lead','member')
            JOIN channel_messages m ON m.channel_id=c.id JOIN channel_message_turns t ON t.inbound_id=m.id AND t.bot_id=seat.bot_id
            JOIN bot_messages a ON a.id=t.agent_message_id AND a.to_agent=t.bot_id AND a.from_agent='channel:'||c.id
            WHERE c.id=? AND t.agent_message_id=? AND a.state='processing' AND a.kind='request' AND a.loop_id IS NULL
            AND g.recipient_agent=? AND g.source_id=? AND g.revoked_at IS NULL)")
            .bind(channel).bind(receipt).bind(ctx.actor_or_main()).bind(source_id).fetch_one(pool).await?);
    }
    let Some(chat) = trusted_chat(pool, ctx).await? else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_handoff_source_grants g JOIN context_sources s ON s.id=g.source_id AND s.ready=1 WHERE g.source_id=? AND g.recipient_agent=? AND g.target_conversation=? AND g.revoked_at IS NULL)")
        .bind(source_id).bind(ctx.actor_or_main()).bind(chat).fetch_one(pool).await?)
}

/// Whether the current live channel turn may read a Context Hub source uploaded directly into
/// its own active channel conversation.
pub async fn can_read_channel_source(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    owner_conversation_id: &str,
) -> Result<bool> {
    if ctx.turn == TurnAuthority::Background || ctx.delegation_depth != 0 {
        return Ok(false);
    }
    let (Some(channel), Some(receipt)) = (
        crate::channel_turn::channel_of_context(ctx),
        ctx.channel_receipt_id.as_deref(),
    ) else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM channels c
            JOIN channel_seats seat ON seat.channel_id=c.id AND seat.bot_id=?3 AND seat.role IN ('lead','member')
            JOIN channel_messages m ON m.channel_id=c.id
            JOIN channel_message_turns t ON t.inbound_id=m.id AND t.bot_id=seat.bot_id
            JOIN bot_messages a ON a.id=t.agent_message_id AND a.to_agent=t.bot_id AND a.from_agent='channel:'||c.id
            WHERE c.id=?1 AND c.state='active' AND c.conversation_id=?2
              AND t.agent_message_id=?4 AND a.state='processing' AND a.kind='request' AND a.loop_id IS NULL)",
    )
    .bind(channel)
    .bind(owner_conversation_id)
    .bind(ctx.actor_or_main())
    .bind(receipt)
    .fetch_one(pool)
    .await?)
}

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WriteNote {
    pub operation_id: String,
    pub handoff_id: Option<String>,
    pub parent_revision: Option<String>,
    pub recipient: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub content: String,
    pub source_ids: Vec<String>,
}

/// Return a prior receipt before rechecking sources, without granting any new access.
pub async fn replay(pool: &SqlitePool, author: &str, input: &WriteNote) -> Result<Option<String>> {
    let row = sqlx::query("SELECT payload, revision_id FROM context_handoff_operations WHERE author=? AND operation_id=?")
        .bind(author).bind(&input.operation_id).fetch_optional(pool).await?;
    let Some(row) = row else { return Ok(None) };
    let payload = serde_json::to_string(input).map_err(|e| AppError::Validation(e.to_string()))?;
    if row.get::<String, _>("payload") != payload {
        return Err(AppError::Conflict(
            "operation ID already used for another handoff write".into(),
        ));
    }
    Ok(Some(row.get("revision_id")))
}

pub async fn write(pool: &SqlitePool, author: &str, input: &WriteNote) -> Result<String> {
    let payload = serde_json::to_string(input).map_err(|e| AppError::Validation(e.to_string()))?;
    let mut tx = pool.begin().await?;
    // Write first to serialize concurrent writers, then check receipts and compare-and-swap.
    sqlx::query("UPDATE context_handoffs SET head_revision=head_revision WHERE id=?")
        .bind(input.handoff_id.as_deref().unwrap_or(""))
        .execute(&mut *tx)
        .await?;
    if let Some(row) = sqlx::query("SELECT payload, revision_id FROM context_handoff_operations WHERE author=? AND operation_id=?")
        .bind(author).bind(&input.operation_id).fetch_optional(&mut *tx).await? {
        if row.get::<String,_>("payload") != payload { return Err(AppError::Conflict("operation ID already used for another handoff write".into())); }
        return Ok(row.get("revision_id"));
    }
    let revision = Uuid::new_v4().to_string();
    let id = input
        .handoff_id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    if input.handoff_id.is_some() {
        let head_author: Option<String> = sqlx::query_scalar(
            "SELECT r.author FROM context_handoffs h \
             JOIN context_handoff_revisions r ON r.id=h.head_revision \
             WHERE h.id=? AND h.recipient=? AND h.scope_kind=? AND h.scope_id=?",
        )
        .bind(&id)
        .bind(&input.recipient)
        .bind(&input.scope_kind)
        .bind(&input.scope_id)
        .fetch_optional(&mut *tx)
        .await?;
        match head_author.as_deref() {
            None => {
                return Err(AppError::Conflict(
                    "handoff is outside scope or does not exist".into(),
                ));
            }
            Some(current_author) if current_author != author => {
                return Err(AppError::Conflict(
                    "handoff belongs to a different author".into(),
                ));
            }
            Some(_) => {}
        }
        let result = sqlx::query("UPDATE context_handoffs SET head_revision=? WHERE id=? AND head_revision=? AND recipient=? AND scope_kind=? AND scope_id=?")
            .bind(&revision).bind(&id).bind(&input.parent_revision).bind(&input.recipient).bind(&input.scope_kind).bind(&input.scope_id).execute(&mut *tx).await?;
        if result.rows_affected() != 1 {
            return Err(AppError::Conflict(
                "handoff changed; refresh and retry".into(),
            ));
        }
    } else {
        if input.parent_revision.is_some() {
            return Err(AppError::Validation(
                "new handoff cannot have a parent revision".into(),
            ));
        }
        sqlx::query("INSERT INTO context_handoffs(id,recipient,scope_kind,scope_id,head_revision) VALUES(?,?,?,?,?)")
            .bind(&id).bind(&input.recipient).bind(&input.scope_kind).bind(&input.scope_id).bind(&revision).execute(&mut *tx).await?;
    }
    sqlx::query("INSERT INTO context_handoff_revisions(id,handoff_id,parent_revision,author,content,source_ids) VALUES(?,?,?,?,?,?)")
        .bind(&revision).bind(&id).bind(&input.parent_revision).bind(author).bind(&input.content)
        .bind(serde_json::to_string(&input.source_ids).map_err(|e| AppError::Validation(e.to_string()))?).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO context_handoff_operations(operation_id,author,payload,revision_id) VALUES(?,?,?,?)")
        .bind(&input.operation_id).bind(author).bind(payload).bind(&revision).execute(&mut *tx).await?;
    rushdino_context::sync_handoff_revision_in(
        &mut tx,
        &rushdino_context::HandoffGraphRecord {
            revision_id: revision.clone(),
            parent_revision: input.parent_revision.clone(),
            recipient: input.recipient.clone(),
            author: author.to_owned(),
            scope_kind: input.scope_kind.clone(),
            scope_id: input.scope_id.clone(),
            content: input.content.clone(),
            created_at: chrono::Utc::now().to_rfc3339(),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(revision)
}

/// Freeze the selected revisions on the first admission of this event, including an empty set.
pub async fn snapshot(
    pool: &SqlitePool,
    event: &str,
    recipient: &str,
    chat: Option<&str>,
    mission: Option<&str>,
) -> Result<String> {
    snapshot_with_receipt(pool, event, recipient, chat, mission, None).await
}

pub async fn snapshot_with_receipt(
    pool: &SqlitePool,
    event: &str,
    recipient: &str,
    chat: Option<&str>,
    mission: Option<&str>,
    receipt: Option<&str>,
) -> Result<String> {
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query("INSERT OR IGNORE INTO context_handoff_snapshots(event_id,recipient,scope_chat,scope_mission) VALUES(?,?,?,?)")
        .bind(event).bind(recipient).bind(chat).bind(mission).execute(&mut *tx).await?;
    if inserted.rows_affected() == 1 {
        sqlx::query("INSERT INTO context_handoff_snapshot_revisions(event_id,revision_id) SELECT ?,head_revision FROM context_handoffs WHERE recipient=? AND ((scope_kind='chat' AND scope_id=?) OR (scope_kind='mission' AND scope_id=?) OR (scope_kind='space' AND scope_id = COALESCE((SELECT MIN(space_id) FROM space_files WHERE mission_id=? AND ? IS NOT NULL HAVING count(DISTINCT space_id)=1), (SELECT MIN(space_id) FROM space_files WHERE conversation_id=? AND ? IS NOT NULL HAVING count(DISTINCT space_id)=1))))")
            .bind(event).bind(recipient).bind(chat).bind(mission).bind(mission).bind(mission).bind(chat).bind(chat).execute(&mut *tx).await?;
    } else {
        let row = sqlx::query("SELECT recipient,scope_chat,scope_mission FROM context_handoff_snapshots WHERE event_id=?").bind(event).fetch_one(&mut *tx).await?;
        if row.get::<String, _>(0) != recipient
            || row.get::<Option<String>, _>(1).as_deref() != chat
            || row.get::<Option<String>, _>(2).as_deref() != mission
        {
            return Err(AppError::Conflict(
                "handoff snapshot event belongs to a different scope".into(),
            ));
        }
    }
    let rows = sqlx::query("SELECT r.id,r.handoff_id,r.author,r.content,r.source_ids FROM context_handoff_snapshot_revisions s JOIN context_handoff_revisions r ON r.id=s.revision_id JOIN context_handoffs h ON h.id=r.handoff_id WHERE s.event_id=? AND (h.scope_kind <> 'space' OR h.scope_id = COALESCE((SELECT MIN(f.space_id) FROM space_files f WHERE f.mission_id=? AND ? IS NOT NULL HAVING count(DISTINCT f.space_id)=1), (SELECT MIN(f.space_id) FROM space_files f WHERE f.conversation_id=? AND ? IS NOT NULL HAVING count(DISTINCT f.space_id)=1))) ORDER BY r.rowid DESC")
        .bind(event).bind(mission).bind(mission).bind(chat).bind(chat).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    if rows.is_empty() {
        return Ok(String::new());
    }
    let total = rows.len();
    let mut notes = Vec::new();
    for row in rows.into_iter().take(12) {
        let ids: Vec<String> = serde_json::from_str(&row.get::<String, _>("source_ids"))
            .map_err(|e| AppError::Agent(format!("invalid handoff source list: {e}")))?;
        let mut allowed = Vec::new();
        for id in ids {
            let can_read: bool = if chat
                .and_then(crate::channel_turn::channel_of_conversation)
                .is_some()
            {
                let context = ToolExecutionContext {
                    actor_id: recipient.to_owned(),
                    conversation_id: chat.map(str::to_owned),
                    channel_receipt_id: receipt.map(str::to_owned),
                    ..Default::default()
                };
                can_read_granted_source(pool, &context, &id).await?
            } else {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_sources s WHERE s.id=? AND s.ready=1 AND (s.conversation_id=? OR EXISTS(SELECT 1 FROM context_handoff_source_grants g WHERE g.source_id=s.id AND g.recipient_agent=? AND g.target_conversation=? AND g.revoked_at IS NULL)))")
                    .bind(&id).bind(chat).bind(recipient).bind(chat).fetch_one(pool).await?
            };
            if can_read {
                allowed.push(format!("rushdino://source/{id}"));
            }
        }
        // Keep the inline prompt bounded even when every note has many source links.
        allowed.truncate(4);
        notes.push(serde_json::json!({
            "handoff_id": row.get::<String, _>("handoff_id"),
            "revision": row.get::<String, _>("id"),
            "author": row.get::<String, _>("author"),
            "summary": row.get::<String, _>("content").chars().take(512).collect::<String>(),
            "sources": allowed,
        }));
    }
    let encoded = serde_json::to_string(&notes).map_err(|e| AppError::Agent(e.to_string()))?;
    let out = format!(
        chat_prompt!(teamwork.handoff),
        total = total,
        encoded = encoded
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::db::open_and_migrate;

    #[tokio::test]
    async fn silent_writes_are_idempotent_conflict_checked_and_frozen_across_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handoff.db");
        let pool = open_and_migrate(&path).await.unwrap();
        sqlx::query("INSERT INTO context_sources(id,conversation_id,name,size,sha256,ready,updated_at) VALUES('source','other','mix',0,'hash',1,0)").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO context_handoff_source_grants(id,source_id,recipient_agent,target_conversation,granted_by) VALUES('grant','source','editor','seoul','operator')").execute(&pool).await.unwrap();
        let mut reader = ToolExecutionContext {
            actor_id: "editor".into(),
            operator_chat_id: Some("seoul".into()),
            ..Default::default()
        };
        assert!(can_read_granted_source(&pool, &reader, "source")
            .await
            .unwrap());
        reader.actor_id = "other".into();
        assert!(!can_read_granted_source(&pool, &reader, "source")
            .await
            .unwrap());
        reader.actor_id = "editor".into();
        reader.operator_chat_id = Some("other".into());
        assert!(!can_read_granted_source(&pool, &reader, "source")
            .await
            .unwrap());
        reader.operator_chat_id = Some("seoul".into());
        let mut note = WriteNote {
            operation_id: "op1".into(),
            handoff_id: None,
            parent_revision: None,
            recipient: "editor".into(),
            scope_kind: "chat".into(),
            scope_id: "seoul".into(),
            content: "mix v1".into(),
            source_ids: vec!["source".into()],
        };
        let first = write(&pool, "audio", &note).await.unwrap();
        assert_eq!(write(&pool, "audio", &note).await.unwrap(), first);
        let id: String =
            sqlx::query_scalar("SELECT handoff_id FROM context_handoff_revisions WHERE id=?")
                .bind(&first)
                .fetch_one(&pool)
                .await
                .unwrap();
        let before = snapshot(&pool, "event1", "editor", Some("seoul"), None)
            .await
            .unwrap();
        note.operation_id = "op2".into();
        note.handoff_id = Some(id);
        note.parent_revision = Some(first.clone());
        note.content = "mix v2".into();
        let second = write(&pool, "audio", &note).await.unwrap();
        note.operation_id = "op3".into();
        note.content = "stale".into();
        assert!(matches!(
            write(&pool, "audio", &note).await,
            Err(AppError::Conflict(_))
        ));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM bot_messages")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        pool.close().await;
        let pool = open_and_migrate(&path).await.unwrap();
        assert_eq!(
            snapshot(&pool, "event1", "editor", Some("seoul"), None)
                .await
                .unwrap(),
            before
        );
        assert!(before.contains("rushdino://source/source"));
        sqlx::query("UPDATE context_handoff_source_grants SET revoked_at='now' WHERE id='grant'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!can_read_granted_source(&pool, &reader, "source")
            .await
            .unwrap());
        assert!(!snapshot(&pool, "event1", "editor", Some("seoul"), None)
            .await
            .unwrap()
            .contains("rushdino://source/source"));
        let after = snapshot(&pool, "event2", "editor", Some("seoul"), None)
            .await
            .unwrap();
        assert!(after.contains("mix v2") && after.contains(&second));
        assert!(!after.contains("mix v1"));
        assert!(snapshot(&pool, "event3", "editor", Some("other"), None)
            .await
            .unwrap()
            .is_empty());
        assert!(snapshot(&pool, "event4", "other", Some("seoul"), None)
            .await
            .unwrap()
            .is_empty());
    }
    #[tokio::test]
    async fn large_backlog_has_bounded_summaries_and_opens_only_frozen_revisions() {
        use crate::tool_contract::Tool;
        let dir = tempfile::tempdir().unwrap();
        let pool = std::sync::Arc::new(
            open_and_migrate(&dir.path().join("notes.db"))
                .await
                .unwrap(),
        );
        let mut first = String::new();
        for i in 0..25 {
            let note = WriteNote {
                operation_id: format!("op{i}"),
                handoff_id: None,
                parent_revision: None,
                recipient: "editor".into(),
                scope_kind: "chat".into(),
                scope_id: "seoul".into(),
                content: format!("note-{i}:{}", "x".repeat(7500)),
                source_ids: vec![],
            };
            let revision = write(&pool, "audio", &note).await.unwrap();
            if i == 0 {
                first = revision;
            }
        }
        let summary = snapshot(&pool, "run:run1", "editor", Some("seoul"), None)
            .await
            .unwrap();
        assert!(
            summary.len() < 20_000 && summary.contains("note-24") && !summary.contains("note-0:")
        );
        let tool = crate::tools::context_handoff::ContextHandoffReadTool::new(pool.clone());
        let mut ctx = ToolExecutionContext {
            actor_id: "editor".into(),
            run_id: Some("run1".into()),
            operator_chat_id: Some("seoul".into()),
            ..Default::default()
        };
        let opened = tool
            .execute_with_context(&ctx, serde_json::json!({"revision":first}))
            .await
            .unwrap();
        assert!(opened.contains("note-0:") && opened.contains(&"x".repeat(7500)));
        let first_page = tool
            .execute_with_context(&ctx, serde_json::json!({}))
            .await
            .unwrap();
        assert!(first_page.contains("note-24"));
        let page: serde_json::Value = serde_json::from_str(&first_page).unwrap();
        assert_eq!(page["next_offset"], 20);
        let second_page = tool
            .execute_with_context(&ctx, serde_json::json!({"offset":20}))
            .await
            .unwrap();
        assert!(second_page.contains("note-0:"));
        ctx.delegation_depth = 1;
        assert!(tool
            .execute_with_context(&ctx, serde_json::json!({"revision":first}))
            .await
            .is_err());
        ctx.delegation_depth = 0;
        ctx.actor_id = "other".into();
        assert!(tool
            .execute_with_context(&ctx, serde_json::json!({"revision":first}))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn handoff_write_enforces_author_and_hides_content_on_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let pool = open_and_migrate(&dir.path().join("handoff-auth.db"))
            .await
            .unwrap();
        let mut note = WriteNote {
            operation_id: "op-a".into(),
            handoff_id: None,
            parent_revision: None,
            recipient: "editor".into(),
            scope_kind: "chat".into(),
            scope_id: "seoul".into(),
            content: "TOP_SECRET_CONTENT".into(),
            source_ids: vec!["secret-src-1".into()],
        };
        let rev = write(&pool, "author-a", &note).await.unwrap();
        let hid: String =
            sqlx::query_scalar("SELECT handoff_id FROM context_handoff_revisions WHERE id=?")
                .bind(&rev)
                .fetch_one(&pool)
                .await
                .unwrap();

        // Different author cannot overwrite even with the right parent revision.
        note.operation_id = "op-b".into();
        note.handoff_id = Some(hid.clone());
        note.parent_revision = Some(rev.clone());
        note.content = "hijack".into();
        let err = write(&pool, "author-b", &note).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("different author"), "{msg}");
        assert!(!msg.contains("TOP_SECRET_CONTENT") && !msg.contains("secret-src-1"));

        // Same author with stale parent gets a generic conflict without leaking content/sources.
        note.operation_id = "op-c".into();
        note.parent_revision = Some("stale-rev".into());
        let err = write(&pool, "author-a", &note).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            !msg.contains("TOP_SECRET_CONTENT") && !msg.contains("secret-src-1"),
            "{msg}"
        );
    }

    #[tokio::test]
    async fn trusted_chat_allows_main_team_wake_on_space_file_chat_and_snapshot_falls_back_to_chat()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = open_and_migrate(&dir.path().join("handoff-space.db"))
            .await
            .unwrap();
        sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp1', 'App', '/tmp/app')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
             VALUES ('sf1', 'sp1', 'doc.md', 'conv-sf1', 'space-file-sf1')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let wake_ctx = ToolExecutionContext {
            actor_id: "main".into(),
            actor_is_main: true,
            turn: TurnAuthority::Agent,
            conversation_id: Some("conv-sf1".into()),
            ..Default::default()
        };
        assert_eq!(
            trusted_chat(&pool, &wake_ctx).await.unwrap().as_deref(),
            Some("conv-sf1")
        );

        write(
            &pool,
            "scout",
            &WriteNote {
                operation_id: "op-sp".into(),
                handoff_id: None,
                parent_revision: None,
                recipient: "main".into(),
                scope_kind: "space".into(),
                scope_id: "sp1".into(),
                content: "Space handoff note".into(),
                source_ids: vec![],
            },
        )
        .await
        .unwrap();
        let snap = snapshot(
            &pool,
            "evt-fallback",
            "main",
            Some("conv-sf1"),
            Some("other-mission"),
        )
        .await
        .unwrap();
        assert!(snap.contains("Space handoff note"), "{snap}");
    }
}
