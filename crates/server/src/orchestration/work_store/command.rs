//! Shared transactional replay, compare-and-swap and durable receipt primitives.
use super::{decode, StoreError};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};
pub(super) async fn replay(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    id: &str,
    digest: &str,
) -> Result<Option<Value>, StoreError> {
    let row=sqlx::query("SELECT payload_digest,response_json FROM orchestration_command_receipts WHERE owner_id=? AND work_id=? AND command_id=?").bind(owner).bind(work).bind(id).fetch_optional(&mut **tx).await?;
    row.map(|r| {
        if r.try_get::<String, _>("payload_digest")? != digest {
            return Err(StoreError::conflict("command_content_conflict"));
        }
        let mut v: Value = decode(r.try_get("response_json")?, "receipt")?;
        v["replayed"] = json!(true);
        Ok(v)
    })
    .transpose()
}
pub(super) async fn check_work(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    version: u64,
    revision: &Option<String>,
) -> Result<(), StoreError> {
    let row=sqlx::query("SELECT work_version,revision_id,state,deadline_at FROM orchestration_works WHERE owner_id=? AND work_id=?").bind(owner).bind(work).fetch_optional(&mut **tx).await?.ok_or(StoreError::NotFound)?;
    // No new command ID can bypass a committed cancel fence.
    if super::cancellation::fenced_tx(tx, owner, work).await? {
        return Err(StoreError::conflict("work_cancelled"));
    }
    if row.try_get::<i64, _>("work_version")? as u64 != version
        || row.try_get::<Option<String>, _>("revision_id")? != *revision
    {
        return Err(StoreError::conflict("stale_work_version"));
    }
    if !matches!(
        row.try_get::<String, _>("state")?.as_str(),
        "waiting_for_connection" | "waiting_for_input"
    ) {
        return Err(StoreError::conflict("work_not_waiting"));
    }
    if row.try_get::<String, _>("deadline_at")? <= super::stamp(super::now()) {
        return Err(StoreError::budget("deadline_expired"));
    }
    Ok(())
}
pub(super) async fn receipt(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    id: &str,
    digest: &str,
    operation: &str,
    extra: Value,
) -> Result<Value, StoreError> {
    let row=sqlx::query("SELECT work_version,event_cursor,run_id,revision_id FROM orchestration_works WHERE owner_id=? AND work_id=?").bind(owner).bind(work).fetch_one(&mut **tx).await?;
    let receipt_id = uuid::Uuid::new_v4().to_string();
    let at = super::stamp(super::now());
    let mut v = json!({"schemaVersion":1,"workId":work,"runId":row.try_get::<Option<String>,_>("run_id")?,"revisionId":row.try_get::<Option<String>,_>("revision_id")?,"workVersion":row.try_get::<i64,_>("work_version")?,"eventCursor":row.try_get::<i64,_>("event_cursor")?,"replayed":false,"receipt":{"receiptId":receipt_id,"commandId":id,"operation":operation,"canonicalizationVersion":1,"payloadDigest":digest,"verdict":"accepted","committedAt":at}});
    if let Some(fields) = extra.as_object() {
        for (k, value) in fields {
            v[k] = value.clone();
        }
    }
    sqlx::query("INSERT INTO orchestration_command_receipts(receipt_id,owner_id,work_id,command_id,operation,canonicalization_version,payload_digest,verdict,response_json,committed_at) VALUES(?,?,?,?,?,1,?,'accepted',?,?)").bind(receipt_id).bind(owner).bind(work).bind(id).bind(operation).bind(digest).bind(v.to_string()).bind(at).execute(&mut **tx).await?;
    Ok(v)
}
