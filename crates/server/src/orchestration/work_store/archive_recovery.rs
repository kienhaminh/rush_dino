//! Durable result archive registration and bounded recovery index reads.
use super::{events, now, stamp, StoreError, WorkStore};
use crate::orchestration::result_archive::{ProcessIdentity, ResultArchive};
use serde_json::json;
use sqlx::{Row, Sqlite, Transaction};

const RECOVERY_PAGE_SIZE: i64 = 64;

#[derive(Clone, Debug)]
pub(in crate::orchestration) struct ArchiveCandidate {
    pub audit_cursor: i64,
    pub invocation_id: String,
    pub owner_id: String,
    pub work_id: String,
    pub kind: String,
    pub archive_id: Option<String>,
    pub payload_digest: Option<String>,
    pub process_identity_json: Option<String>,
}

impl WorkStore {
    /// There can only be one unresolved execution slot; the registered page audits
    /// one bounded history page per pass, wrapping after the final page.
    pub(in crate::orchestration) async fn recoverable_result_archives(
        &self,
        after: i64,
    ) -> Result<(Vec<ArchiveCandidate>, Vec<ArchiveCandidate>), StoreError> {
        let pending = sqlx::query("SELECT i.invocation_id,i.owner_id,i.work_id,CASE WHEN i.class IN ('planning','coding') THEN i.class ELSE 'probe' END AS kind FROM orchestration_invocations i WHERE i.state IN ('launch_intent','running','unknown') AND i.result_json IS NULL ORDER BY i.created_at LIMIT ?")
            .bind(RECOVERY_PAGE_SIZE).fetch_all(&self.pool).await?
            .into_iter().map(|row| Ok(ArchiveCandidate {
                audit_cursor: 0, invocation_id: row.try_get("invocation_id")?, owner_id: row.try_get("owner_id")?,
                work_id: row.try_get("work_id")?, kind: row.try_get("kind")?, archive_id: None,
                payload_digest: None, process_identity_json: None,
            })).collect::<Result<Vec<_>, StoreError>>()?;
        let registered = sqlx::query("SELECT rowid AS audit_cursor,invocation_id,owner_id,work_id,kind,archive_id,payload_digest,process_identity_json FROM orchestration_result_archives WHERE rowid>? ORDER BY rowid LIMIT ?")
            .bind(after).bind(RECOVERY_PAGE_SIZE).fetch_all(&self.pool).await?
            .into_iter().map(|row| Ok(ArchiveCandidate {
                audit_cursor: row.try_get("audit_cursor")?, invocation_id: row.try_get("invocation_id")?, owner_id: row.try_get("owner_id")?,
                work_id: row.try_get("work_id")?, kind: row.try_get("kind")?,
                archive_id: Some(row.try_get("archive_id")?),
                payload_digest: Some(row.try_get("payload_digest")?),
                process_identity_json: Some(row.try_get("process_identity_json")?),
            })).collect::<Result<Vec<_>, StoreError>>()?;
        Ok((pending, registered))
    }

    /// Keep issue reporting observable and one-shot across the periodic recovery worker.
    pub(in crate::orchestration) async fn record_result_archive_issue(
        &self,
        invocation_id: &str,
        code: &str,
        archive_id: Option<&str>,
        payload_digest: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT owner_id,work_id FROM orchestration_invocations WHERE invocation_id=?",
        )
        .bind(invocation_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(());
        };
        let owner: String = row.try_get("owner_id")?;
        let work: String = row.try_get("work_id")?;
        let exists: bool = if code.ends_with("_missing") {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_events WHERE owner_id=? AND work_id=? AND event_type='result_archive_issue' AND json_extract(payload_json,'$.invocationId')=?)")
                .bind(&owner).bind(&work).bind(invocation_id).fetch_one(&mut *tx).await?
        } else {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_events WHERE owner_id=? AND work_id=? AND event_type='result_archive_issue' AND json_extract(payload_json,'$.invocationId')=? AND (json_extract(payload_json,'$.code')=? OR ? IN ('result_archive_missing','registered_archive_missing')))")
                .bind(&owner).bind(&work).bind(invocation_id).bind(code).bind(code).fetch_one(&mut *tx).await?
        };
        if !exists {
            events::bump_work(
                &mut tx,
                &owner,
                &work,
                "result_archive_issue",
                &json!({"invocationId": invocation_id, "code": code,
                    "archiveId": archive_id, "payloadDigest": payload_digest}),
                &stamp(now()),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Called inside the result transaction. The archived process identity must match
/// the identity already recorded at the spawn barrier before any outcome is trusted.
pub(super) async fn register_result_archive_tx(
    tx: &mut Transaction<'_, Sqlite>,
    archive: &ResultArchive,
) -> Result<bool, StoreError> {
    archive.validate(None)?;
    let row = sqlx::query("SELECT owner_id,work_id,class,state,process_id,process_token,process_start_marker,result_json FROM orchestration_invocations WHERE invocation_id=?")
        .bind(&archive.invocation_id).fetch_optional(&mut **tx).await?.ok_or(StoreError::NotFound)?;
    let owner: String = row.try_get("owner_id")?;
    let work: String = row.try_get("work_id")?;
    let class: String = row.try_get("class")?;
    let state: String = row.try_get("state")?;
    let result_json: Option<String> = row.try_get("result_json")?;
    if owner != archive.owner_id
        || work != archive.work_id
        || (if matches!(class.as_str(), "planning" | "coding") {
            class.as_str()
        } else {
            "probe"
        }) != archive.kind_str()
    {
        return Err(StoreError::Conflict("result_archive_identity_conflict"));
    }
    let process_id = row
        .try_get::<Option<i64>, _>("process_id")?
        .map(|pid| u32::try_from(pid).map_err(|_| StoreError::Corrupt("process identity")))
        .transpose()?;
    let process_token: Option<String> = row.try_get("process_token")?;
    let process_start_marker: Option<String> = row.try_get("process_start_marker")?;
    let database_identity = match (process_id, process_token) {
        (Some(pid), Some(invocation_token)) => Some(ProcessIdentity {
            pid,
            invocation_token,
            start_marker: process_start_marker,
        }),
        (None, None) if process_start_marker.is_none() => None,
        _ => return Err(StoreError::Corrupt("process identity")),
    };
    if database_identity != archive.process_identity {
        return Err(StoreError::Conflict(
            "result_archive_process_identity_conflict",
        ));
    }
    if result_json.is_some() {
        let registered = sqlx::query("SELECT archive_id,kind,owner_id,work_id,payload_digest,process_identity_json FROM orchestration_result_archives WHERE invocation_id=?")
            .bind(&archive.invocation_id).fetch_optional(&mut **tx).await?;
        let Some(registered) = registered else {
            return Err(StoreError::Conflict(
                "result_already_registered_without_archive",
            ));
        };
        let exact = registered.try_get::<String, _>("archive_id")? == archive.archive_id
            && registered.try_get::<String, _>("kind")? == archive.kind_str()
            && registered.try_get::<String, _>("owner_id")? == archive.owner_id
            && registered.try_get::<String, _>("work_id")? == archive.work_id
            && registered.try_get::<String, _>("payload_digest")? == archive.payload_digest
            && registered.try_get::<String, _>("process_identity_json")?
                == archive.process_identity_json()?;
        if exact {
            return Ok(false);
        }
        return Err(StoreError::Conflict("result_archive_registration_conflict"));
    }
    if !matches!(state.as_str(), "launch_intent" | "running" | "unknown") {
        return Err(StoreError::Conflict("result_archive_invocation_state"));
    }
    let existing =
        sqlx::query("SELECT archive_id FROM orchestration_result_archives WHERE invocation_id=?")
            .bind(&archive.invocation_id)
            .fetch_optional(&mut **tx)
            .await?;
    if existing.is_some() {
        return Err(StoreError::Corrupt("orphan result archive registration"));
    }
    let at = stamp(now());
    sqlx::query("INSERT INTO orchestration_result_archives(invocation_id,archive_id,kind,owner_id,work_id,payload_digest,process_identity_json,registered_at) VALUES(?,?,?,?,?,?,?,?)")
        .bind(&archive.invocation_id).bind(&archive.archive_id).bind(archive.kind_str())
        .bind(&archive.owner_id).bind(&archive.work_id).bind(&archive.payload_digest)
        .bind(archive.process_identity_json()?).bind(&at).execute(&mut **tx).await?;
    events::bump_work(
        tx,
        &archive.owner_id,
        &archive.work_id,
        "result_archive_registered",
        &json!({"invocationId": archive.invocation_id, "archiveId": archive.archive_id,
            "kind": archive.kind_str(), "payloadDigest": archive.payload_digest}),
        &at,
    )
    .await?;
    Ok(true)
}
