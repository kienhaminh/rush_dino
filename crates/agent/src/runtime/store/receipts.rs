use chrono::Utc;
use sqlx::Row;

use rushdino_common::Result;

use super::RunStore;

/// A new reservation, an uncertain prior attempt, or an immutable admission receipt.
pub struct RunCommandAdmission {
    reserved: bool,
    receipt: Option<serde_json::Value>,
}

impl RunCommandAdmission {
    pub fn is_reserved(&self) -> bool {
        self.reserved
    }

    pub fn receipt(&self) -> Option<&serde_json::Value> {
        self.receipt.as_ref()
    }
}

impl RunStore {
    pub(crate) async fn lookup_run_command_in(
        conn: &mut sqlx::SqliteConnection,
        owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<RunCommandAdmission>> {
        let row = sqlx::query(
            "SELECT payload_digest, receipt_json FROM runtime_run_command_admissions \
             WHERE logical_owner=? AND request_id=?",
        )
        .bind(owner)
        .bind(request_id)
        .fetch_optional(&mut *conn)
        .await?;
        row.map(|row| {
            if row.get::<String, _>("payload_digest") != digest {
                return Err(rushdino_common::AppError::Conflict(
                    "request_content_conflict".into(),
                ));
            }
            let receipt: Option<String> = row.get("receipt_json");
            Ok(RunCommandAdmission {
                reserved: false,
                // Corrupt or unfinished evidence is uncertain, never permission to retry.
                receipt: receipt.and_then(|json| serde_json::from_str(&json).ok()),
            })
        })
        .transpose()
    }

    pub(crate) async fn insert_completed_run_command_in(
        conn: &mut sqlx::SqliteConnection,
        owner: &str,
        request_id: &str,
        digest: &str,
        run_id: &str,
        receipt: &serde_json::Value,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO runtime_run_command_admissions \
             (logical_owner,request_id,payload_digest,run_id,receipt_json,created_at,completed_at) \
             VALUES(?,?,?,?,?,?,?)",
        )
        .bind(owner)
        .bind(request_id)
        .bind(digest)
        .bind(run_id)
        .bind(receipt.to_string())
        .bind(&now)
        .bind(&now)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    pub(crate) async fn lookup_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<RunCommandAdmission>> {
        let mut conn = self.pool.acquire().await?;
        Self::lookup_run_command_in(&mut conn, owner, request_id, digest).await
    }

    pub(crate) async fn reserve_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<RunCommandAdmission> {
        let inserted = sqlx::query(
            "INSERT INTO runtime_run_command_admissions \
             (logical_owner,request_id,payload_digest,created_at) VALUES(?,?,?,?) \
             ON CONFLICT(logical_owner,request_id) DO NOTHING",
        )
        .bind(owner)
        .bind(request_id)
        .bind(digest)
        .bind(Utc::now().to_rfc3339())
        .execute(self.pool.as_ref())
        .await?;
        if inserted.rows_affected() == 1 {
            return Ok(RunCommandAdmission {
                reserved: true,
                receipt: None,
            });
        }
        self.lookup_run_command(owner, request_id, digest)
            .await?
            .ok_or_else(|| {
                rushdino_common::AppError::Agent("run admission reservation disappeared".into())
            })
    }

    pub(crate) async fn complete_run_command(
        &self,
        owner: &str,
        request_id: &str,
        digest: &str,
        run_id: &str,
        receipt: &serde_json::Value,
    ) -> Result<()> {
        let updated = sqlx::query(
            "UPDATE runtime_run_command_admissions SET run_id=?,receipt_json=?,completed_at=? \
             WHERE logical_owner=? AND request_id=? AND payload_digest=? AND receipt_json IS NULL",
        )
        .bind(run_id)
        .bind(receipt.to_string())
        .bind(Utc::now().to_rfc3339())
        .bind(owner)
        .bind(request_id)
        .bind(digest)
        .execute(self.pool.as_ref())
        .await?;
        if updated.rows_affected() != 1 {
            return Err(rushdino_common::AppError::Conflict(
                "run admission receipt cannot be replaced".into(),
            ));
        }
        Ok(())
    }
}
