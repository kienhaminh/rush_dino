//! Check the staged database before switching homes. A broken link must fail the import.
use futures::TryStreamExt;
use rushdino_common::{AppError, Result};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};

pub(super) async fn verify(conn: &mut SqliteConnection) -> Result<()> {
    let sources: Vec<(String, i64, String)> =
        sqlx::query_as("SELECT id,size,sha256 FROM context_hub_sources WHERE ready=1")
            .fetch_all(&mut *conn)
            .await?;
    for (id, size, digest) in sources {
        let mut hash = Sha256::new();
        let mut length = 0_i64;
        let mut pieces = sqlx::query(
            "SELECT offset,bytes FROM context_hub_pieces WHERE source_id=? ORDER BY offset",
        )
        .bind(&id)
        .fetch(&mut *conn);
        while let Some(row) = pieces.try_next().await? {
            let bytes: &[u8] = row.try_get("bytes")?;
            if row.get::<i64, _>("offset") != length || bytes.is_empty() {
                return Err(AppError::Validation(format!(
                    "Invalid source piece in backup: {id}"
                )));
            }
            hash.update(bytes);
            length += bytes.len() as i64;
        }
        if length != size || hex::encode(hash.finalize()) != digest {
            return Err(AppError::Validation(format!(
                "Source checksum mismatch in backup: {id}"
            )));
        }
    }
    let mut pages =
        sqlx::query("SELECT content,revision FROM knowledge_revisions").fetch(&mut *conn);
    while let Some(row) = pages.try_next().await? {
        let content: &str = row.try_get("content")?;
        if hex::encode(Sha256::digest(content.as_bytes())) != row.get::<String, _>("revision") {
            return Err(AppError::Validation(
                "Knowledge checksum mismatch in backup".into(),
            ));
        }
    }
    drop(pages);
    let mut releases = sqlx::query("SELECT id,archive FROM knowledge_releases").fetch(&mut *conn);
    while let Some(row) = releases.try_next().await? {
        let archive: &[u8] = row.try_get("archive")?;
        if hex::encode(Sha256::digest(archive)) != row.get::<String, _>("id") {
            return Err(AppError::Validation(
                "Knowledge release checksum mismatch in backup".into(),
            ));
        }
    }
    drop(releases);
    let broken:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_result_receipts r, json_each(r.manifest_json) f
        WHERE NOT EXISTS(SELECT 1 FROM context_hub_sources s WHERE s.id=json_extract(f.value,'$.sourceId') AND s.ready=1 AND s.sha256=json_extract(f.value,'$.sha256') AND s.size=json_extract(f.value,'$.size')))").fetch_one(&mut *conn).await?;
    if broken {
        return Err(AppError::Validation(
            "A delivered Result references a missing or different source".into(),
        ));
    }
    Ok(())
}

/// Process live decisions made after the backup, including between staging and apply.
pub(super) async fn keep_withdrawals(conn: &mut SqliteConnection) -> Result<()> {
    for table in [
        "context_handoff_source_grants",
        "context_policy_bindings",
        "knowledge_share_withdrawals",
    ] {
        let present:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM live.sqlite_master WHERE type='table' AND name=?) AND EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name=?)").bind(table).bind(table).fetch_one(&mut *conn).await?;
        if !present {
            continue;
        }
        if table == "knowledge_share_withdrawals" {
            sqlx::query("INSERT OR IGNORE INTO main.knowledge_share_withdrawals SELECT * FROM live.knowledge_share_withdrawals").execute(&mut *conn).await?;
            sqlx::query("DELETE FROM main.knowledge_shares WHERE (space_id,path,revision) IN (SELECT space_id,path,revision FROM main.knowledge_share_withdrawals)").execute(&mut *conn).await?;
        } else {
            sqlx::query(&format!("UPDATE main.{table} SET revoked_at=(SELECT l.revoked_at FROM live.{table} l WHERE l.id=main.{table}.id) WHERE revoked_at IS NULL AND id IN (SELECT id FROM live.{table} WHERE revoked_at IS NOT NULL)")).execute(&mut *conn).await?;
        }
    }
    Ok(())
}
