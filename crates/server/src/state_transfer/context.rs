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
    Ok(())
}

/// Process live decisions made after the backup, including between staging and apply.
pub(super) async fn keep_withdrawals(conn: &mut SqliteConnection) -> Result<()> {
    for table in ["context_handoff_source_grants", "context_policy_bindings"] {
        let present:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM live.sqlite_master WHERE type='table' AND name=?) AND EXISTS(SELECT 1 FROM main.sqlite_master WHERE type='table' AND name=?)").bind(table).bind(table).fetch_one(&mut *conn).await?;
        if !present {
            continue;
        }
        sqlx::query(&format!("UPDATE main.{table} SET revoked_at=(SELECT l.revoked_at FROM live.{table} l WHERE l.id=main.{table}.id) WHERE revoked_at IS NULL AND id IN (SELECT id FROM live.{table} WHERE revoked_at IS NOT NULL)")).execute(&mut *conn).await?;
    }
    Ok(())
}
