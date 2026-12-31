//! Select and edit under the same write lock, within each
//! owner and scope. Never copy chat or private lesson text into the journal.
use super::{store::insert_change, DreamChange};
use rushdino_common::{AppError, Result};
use serde_json::json;
use sqlx::{Sqlite, SqlitePool, Transaction};

type Tx<'a> = Transaction<'a, Sqlite>;

pub(crate) async fn tidy(pool: &SqlitePool, dream: &str, limit: usize) -> Result<usize> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut done = expired_lessons(&mut tx, dream, limit).await?;
    if done < limit {
        done += lessons(&mut tx, dream, limit - done).await?;
    }
    if done < limit {
        done += chats(&mut tx, dream, limit - done).await?;
    }
    if done < limit {
        done += repeated_notes(&mut tx, dream, limit - done).await?;
    }
    crate::runs::count_operations(&mut tx, dream, done).await?;
    tx.commit().await?;
    Ok(done as usize)
}

fn retirement(dream: &str, reason: &str) -> DreamChange {
    let mut change = DreamChange::new(dream, "retire", "applied");
    change.reason = Some(reason.into());
    change.gate = Some("auto".into());
    change.decided_at = Some(change.created_at.clone());
    change
}

// A timestamp supplied by the writer is evidence of expiry. Age, low use and
// changes to the current model or tools alone never authorize retirement.
async fn expired_lessons(tx: &mut Tx<'_>, dream: &str, limit: i64) -> Result<i64> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT id,version FROM memory_lessons
         WHERE removed_at IS NULL AND provenance NOT LIKE 'operator:group:%'
         AND expires_at IS NOT NULL AND julianday(expires_at)<=julianday('now')
         ORDER BY expires_at,id LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    for (id, version) in &rows {
        let mut change = retirement(dream, "Archived a lesson past its explicit expiry");
        change.detail =
            json!({"maintenance":"lesson","lessonId":id,"version":version+1,"expired":true});
        archive_lesson(tx, id, &change).await?;
    }
    Ok(rows.len() as i64)
}

// Preserve case, punctuation, internal whitespace and every dependency. The
// archived row and its revision retain its own provenance, linked to the survivor.
async fn lessons(tx: &mut Tx<'_>, dream: &str, limit: i64) -> Result<i64> {
    let rows: Vec<(String, i64, String, i64)> = sqlx::query_as(
        "WITH ranked AS (
            SELECT id,version,first_value(id) OVER w AS kept,first_value(version) OVER w AS kept_version
            FROM memory_lessons WHERE removed_at IS NULL AND provenance NOT LIKE 'operator:group:%'
            AND (id,version) NOT IN (
                SELECT json_extract(detail_json,'$.lessonId'),json_extract(detail_json,'$.version')+1
                FROM dream_changes WHERE undone_at IS NOT NULL AND json_extract(detail_json,'$.maintenance')='lesson'
            )
            WINDOW w AS (
                PARTITION BY scope,owner,attribute,model_id,tool_name,expires_at,
                    trim(replace(content,char(13,10),char(10))) ORDER BY updated_at DESC,id
            )
         ) SELECT id,version,kept,kept_version FROM ranked WHERE id<>kept ORDER BY id LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    for (id, version, kept, kept_version) in &rows {
        let mut change = retirement(dream, "Archived a duplicate lesson");
        change.detail = json!({"maintenance":"lesson","lessonId":id,"version":version+1,"kept":kept,"keptVersion":kept_version});
        archive_lesson(tx, id, &change).await?;
    }
    Ok(rows.len() as i64)
}

async fn archive_lesson(tx: &mut Tx<'_>, id: &str, change: &DreamChange) -> Result<()> {
    sqlx::query(
        "UPDATE memory_lessons SET removed_at=?2,updated_at=?2,version=version+1 WHERE id=?1",
    )
    .bind(id)
    .bind(&change.created_at)
    .execute(&mut **tx)
    .await?;
    insert_change(tx, change).await
}

// Only shorten a long note if the entire body is pasted twice or three times, paragraph break included.
async fn repeated_notes(tx: &mut Tx<'_>, dream: &str, limit: i64) -> Result<i64> {
    let rows: Vec<(String, i64, String)> = sqlx::query_as(
        "WITH notes AS (
            SELECT id,version,content,substr(content,1,(length(content)-2)/2) AS first_half,
                substr(content,1,(length(content)-4)/3) AS third
            FROM memory_lessons WHERE removed_at IS NULL AND provenance NOT LIKE 'operator:group:%' AND length(content)>512
        ), candidates AS (
            SELECT id,version,CASE
              WHEN content=first_half||char(10,10)||first_half THEN first_half
              WHEN content=third||char(10,10)||third||char(10,10)||third THEN third
            END AS body FROM notes
        ) SELECT id,version,body FROM candidates n
          WHERE trim(body)<>''
          AND NOT EXISTS (SELECT 1 FROM dream_changes d WHERE d.undone_at IS NOT NULL
              AND json_extract(d.detail_json,'$.lessonId')=n.id
              AND json_extract(d.detail_json,'$.version')+1=n.version)
          ORDER BY id LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    for (id, version, body) in &rows {
        let mut change = DreamChange::new(dream, "rephrase", "applied");
        change.reason = Some("Removed a repeated copy of the entire note".into());
        change.gate = Some("auto".into());
        change.decided_at = Some(change.created_at.clone());
        change.detail = json!({"maintenance":"lesson","lessonId":id,"version":version+1});
        sqlx::query(
            "UPDATE memory_lessons SET content=?2,updated_at=?3,version=version+1 WHERE id=?1",
        )
        .bind(id)
        .bind(body)
        .bind(&change.created_at)
        .execute(&mut **tx)
        .await?;
        insert_change(tx, &change).await?;
    }
    Ok(rows.len() as i64)
}

async fn chats(tx: &mut Tx<'_>, dream: &str, limit: i64) -> Result<i64> {
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(
        "WITH ranked AS (
            SELECT i.id,i.channel_id,i.created_at,first_value(i.id) OVER w AS kept,
                   first_value(i.updated_at) OVER w AS stamp
            FROM channel_memory_items i JOIN channels c ON c.id=i.channel_id
            WHERE c.state='active' AND i.kind<>'instruction' AND NOT EXISTS (
                SELECT 1 FROM dream_changes d WHERE d.undone_at IS NOT NULL
                AND json_extract(d.detail_json,'$.chatItemId')=i.id
            )
            WINDOW w AS (PARTITION BY i.channel_id,i.kind,i.text,i.source_message_id,i.written_by
                         ORDER BY i.updated_at DESC,i.id)
         ) SELECT id,channel_id,created_at,kept,stamp FROM ranked r WHERE id<>kept ORDER BY id LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    for (id, channel, created, kept, stamp) in &rows {
        let mut change = retirement(dream, "Removed an exact duplicate chat memory");
        change.detail = json!({"maintenance":"chat","chatItemId":id,"channelId":channel,
            "created":created,"kept":kept,"stamp":stamp});
        sqlx::query("DELETE FROM channel_memory_items WHERE id=?1 AND kind<>'instruction'")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        insert_change(tx, &change).await?;
    }
    Ok(rows.len() as i64)
}

pub(super) async fn restore(tx: &mut Tx<'_>, change: &DreamChange) -> Result<()> {
    let d = &change.detail;
    let now = chrono::Utc::now().to_rfc3339();
    let stale = || AppError::Conflict("Memory changed since cleanup".into());
    let result = match d["maintenance"].as_str() {
        Some("lesson") => sqlx::query("UPDATE memory_lessons SET version=version+1,updated_at=?3,removed_at=NULL,
            expires_at=CASE WHEN ?4 THEN NULL ELSE expires_at END,
            content=(SELECT content FROM memory_lesson_versions WHERE id=?1 AND version=?2-1)
            WHERE id=?1 AND version=?2 AND (?5 IS NULL OR EXISTS (
                SELECT 1 FROM memory_lessons WHERE id=?5 AND version=?6 AND removed_at IS NULL
                AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))
            ))")
            .bind(d["lessonId"].as_str()).bind(d["version"].as_i64()).bind(now)
            .bind(d["expired"].as_bool().unwrap_or(false))
            .bind(d["kept"].as_str()).bind(d["keptVersion"].as_i64()).execute(&mut **tx).await?,
        Some("chat") => sqlx::query(
            "INSERT OR IGNORE INTO channel_memory_items(id,channel_id,kind,text,source_message_id,written_by,created_at,updated_at)
             SELECT ?1,channel_id,kind,text,source_message_id,written_by,?2,?3 FROM channel_memory_items
             WHERE id=?4 AND channel_id=?5 AND updated_at=?6 AND kind<>'instruction'
             AND (SELECT COUNT(*) FROM channel_memory_items WHERE channel_id=?5)<30")
            .bind(d["chatItemId"].as_str()).bind(d["created"].as_str()).bind(now)
            .bind(d["kept"].as_str()).bind(d["channelId"].as_str()).bind(d["stamp"].as_str())
            .execute(&mut **tx).await?,
        _ => return Err(stale()),
    };
    if result.rows_affected() != 1 {
        return Err(stale());
    }
    Ok(())
}
