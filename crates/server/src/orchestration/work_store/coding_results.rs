//! Register evidence without granting completion or inventing test/review acceptance.
use super::{
    archive_recovery::register_result_archive_tx, cancellation, events,
    invocation_results::record_result_tx, now, stamp, StoreError, WorkStore,
};
use crate::orchestration::result_archive::{ArchivePayload, ResultArchive};
use serde_json::json;
use sqlx::Row;

impl WorkStore {
    pub async fn finish_coding_archive(&self, archive: &ResultArchive) -> Result<(), StoreError> {
        let ArchivePayload::Coding {
            settlement,
            known,
            no_launch,
            candidate_id,
            candidate_digest,
        } = &archive.payload
        else {
            return Err(StoreError::Corrupt("coding archive"));
        };
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row=sqlx::query("SELECT owner_id,work_id,revision_id,run_id,node_id FROM orchestration_coding_attempts WHERE attempt_id=?")
            .bind(&archive.invocation_id).fetch_optional(&mut *tx).await?.ok_or(StoreError::NotFound)?;
        let owner: String = row.try_get("owner_id")?;
        let work: String = row.try_get("work_id")?;
        let revision: String = row.try_get("revision_id")?;
        let run: String = row.try_get("run_id")?;
        if owner != archive.owner_id || work != archive.work_id {
            return Err(StoreError::Conflict("coding_archive_identity"));
        }
        if !register_result_archive_tx(&mut tx, archive).await? {
            tx.commit().await?;
            return Ok(());
        }
        record_result_tx(
            &mut tx,
            &archive.invocation_id,
            &archive.result,
            *settlement,
            *known,
            *no_launch,
        )
        .await?;
        let at = stamp(now());
        let state = if !known {
            "unknown"
        } else if candidate_id.is_some() {
            "result_recorded"
        } else {
            "failed"
        };
        let outcome_code = if *known && cancellation::fenced_tx(&mut tx, &owner, &work).await? {
            Some("work_cancelled")
        } else {
            archive.result["code"].as_str()
        };
        sqlx::query("UPDATE orchestration_coding_attempts SET state=?,outcome_code=?,candidate_id=?,updated_at=? WHERE attempt_id=? AND state IN ('pending','unknown')")
            .bind(state).bind(outcome_code).bind(candidate_id).bind(&at).bind(&archive.invocation_id).execute(&mut *tx).await?;
        if !known {
            sqlx::query(
                "UPDATE orchestration_runs SET state='unknown',updated_at=? WHERE run_id=?",
            )
            .bind(&at)
            .bind(&run)
            .execute(&mut *tx)
            .await?;
        }
        if let (Some(id), Some(digest)) = (candidate_id, candidate_digest) {
            sqlx::query("INSERT INTO orchestration_candidates(candidate_id,attempt_id,owner_id,work_id,revision_id,run_id,digest,created_at) VALUES(?,?,?,?,?,?,?,?)")
                .bind(id).bind(&archive.invocation_id).bind(&owner).bind(&work).bind(&revision).bind(&run).bind(digest).bind(&at).execute(&mut *tx).await?;
            events::bump_work(&mut tx,&owner,&work,"candidate_recorded",&json!({"artifactId":id,"digest":digest,"attemptId":archive.invocation_id,"revisionId":revision,"runId":run,"synthetic":true,"verified":false,"completed":false}),&at).await?;
        }
        if *known && !cancellation::fenced_tx(&mut tx, &owner, &work).await? {
            let (work_state, reason) = if candidate_id.is_some() {
                ("verifying", "candidate_recorded")
            } else {
                (
                    "waiting_for_input",
                    archive.result["code"].as_str().unwrap_or("coding_failed"),
                )
            };
            let changed=sqlx::query("UPDATE orchestration_works SET state=?,reason=? WHERE owner_id=? AND work_id=? AND revision_id=? AND run_id=? AND state IN ('executing','unknown')")
                .bind(work_state).bind(reason).bind(&owner).bind(&work).bind(&revision).bind(&run).execute(&mut *tx).await?;
            if changed.rows_affected() == 1 {
                sqlx::query("UPDATE orchestration_runs SET state=?,updated_at=? WHERE run_id=?")
                    .bind(if candidate_id.is_some() {
                        "verifying"
                    } else {
                        "failed"
                    })
                    .bind(&at)
                    .bind(&run)
                    .execute(&mut *tx)
                    .await?;
                events::bump_work(&mut tx,&owner,&work,"coding_result_recorded",&json!({"attemptId":archive.invocation_id,"state":work_state,"reason":reason,"completed":false}),&at).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}
