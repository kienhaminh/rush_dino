//! Owner-scoped candidate metadata; file reads never accept caller-supplied paths.
use super::{StoreError, WorkStore};
use serde_json::{json, Value};
use sqlx::Row;
impl WorkStore {
    pub async fn coding_view(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let rows=sqlx::query("SELECT a.attempt_id,a.revision_id,a.run_id,a.node_id,a.state,a.outcome_code,a.candidate_id,i.state AS execution_state FROM orchestration_coding_attempts a JOIN orchestration_invocations i ON i.invocation_id=a.attempt_id WHERE a.owner_id=? AND a.work_id=? ORDER BY a.created_at LIMIT 100")
            .bind(owner).bind(work).fetch_all(&self.pool).await?;
        let attempts=rows.into_iter().map(|r|Ok(json!({"attemptId":r.try_get::<String,_>("attempt_id")?,"revisionId":r.try_get::<String,_>("revision_id")?,"runId":r.try_get::<String,_>("run_id")?,"nodeId":r.try_get::<String,_>("node_id")?,"state":r.try_get::<String,_>("state")?,"executionState":r.try_get::<String,_>("execution_state")?,"outcomeCode":r.try_get::<Option<String>,_>("outcome_code")?,"artifactId":r.try_get::<Option<String>,_>("candidate_id")?,"synthetic":true}))).collect::<Result<Vec<_>,sqlx::Error>>()?;
        let rows=sqlx::query("SELECT candidate_id,digest,attempt_id,revision_id,run_id FROM orchestration_candidates WHERE owner_id=? AND work_id=? ORDER BY created_at LIMIT 100").bind(owner).bind(work).fetch_all(&self.pool).await?;
        let candidates=rows.into_iter().map(|r|Ok(json!({"artifactId":r.try_get::<String,_>("candidate_id")?,"digest":r.try_get::<String,_>("digest")?,"attemptId":r.try_get::<String,_>("attempt_id")?,"revisionId":r.try_get::<String,_>("revision_id")?,"runId":r.try_get::<String,_>("run_id")?,"verified":false}))).collect::<Result<Vec<_>,sqlx::Error>>()?;
        let workspace:Option<String>=sqlx::query_scalar("SELECT record_json FROM orchestration_worktrees WHERE owner_id=? AND work_id=? ORDER BY created_at DESC LIMIT 1").bind(owner).bind(work).fetch_optional(&self.pool).await?;
        let workspace = workspace
            .map(|s| super::decode::<Value>(s, "worktree record"))
            .transpose()?;
        Ok(json!({"attempts":attempts,"candidates":candidates,"workspace":workspace}))
    }
    pub async fn candidate_digest(
        &self,
        owner: &str,
        work: &str,
        id: &str,
    ) -> Result<Option<String>, StoreError> {
        Ok(sqlx::query_scalar("SELECT digest FROM orchestration_candidates WHERE owner_id=? AND work_id=? AND candidate_id=?").bind(owner).bind(work).bind(id).fetch_optional(&self.pool).await?)
    }
    pub async fn coding_identity(
        &self,
        attempt: &str,
    ) -> Result<(String, String, String), StoreError> {
        Ok(sqlx::query_as("SELECT revision_id,run_id,node_id FROM orchestration_coding_attempts WHERE attempt_id=?").bind(attempt).fetch_one(&self.pool).await?)
    }
}
