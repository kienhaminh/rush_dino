//! Durable accounting-only Work for setup probes. Restart/config edits do not reset limits.
use super::{now, stamp, StoreError, WorkStore};
use rushdino_common::{PilotBudget, PilotConnectionProfile};
use serde_json::json;
impl WorkStore {
    pub async fn setup_work(
        &self,
        owner: &str,
        connection: &str,
    ) -> Result<Option<String>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT work_id FROM orchestration_probe_setups WHERE owner_id=? AND connection_id=?",
        )
        .bind(owner)
        .bind(connection)
        .fetch_optional(&self.pool)
        .await?)
    }
    pub async fn ensure_setup_work(
        &self,
        owner: &str,
        profile: &PilotConnectionProfile,
        budget: &PilotBudget,
    ) -> Result<String, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(id) = sqlx::query_scalar::<_, String>(
            "SELECT work_id FROM orchestration_probe_setups WHERE owner_id=? AND connection_id=?",
        )
        .bind(owner)
        .bind(profile.id())
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(id);
        }
        let id = format!("work_{}", uuid::Uuid::new_v4());
        let at = stamp(now());
        let deadline =
            stamp(now() + chrono::Duration::seconds(budget.max_wall_time_seconds as i64));
        let policy = json!({"schemaVersion":1,"purpose":"connection_setup","connections":[profile],"budget":budget});
        sqlx::query("INSERT INTO orchestration_works(work_id,owner_id,command_id,request,criteria_json,workspace_profile_id,base_ref,base_commit,scope_profile_id,budget_profile_id,policy_snapshot_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,created_at,updated_at) VALUES(?,?,?,'Connection setup probes','[]','connection_setup','none','none','connection_setup',?,?,?,?,'waiting_for_connection','connection_not_probed',1,1,?,?)")
    .bind(&id).bind(owner).bind(uuid::Uuid::new_v4().to_string()).bind(&budget.id).bind(policy.to_string()).bind(serde_json::to_string(budget).map_err(|_|StoreError::invalid("invalid_budget"))?).bind(&deadline).bind(&at).bind(&at).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO orchestration_probe_setups(owner_id,connection_id,work_id) VALUES(?,?,?)",
        )
        .bind(owner)
        .bind(profile.id())
        .bind(&id)
        .execute(&mut *tx)
        .await?;
        super::events::append_tx(
            &mut tx,
            owner,
            &id,
            1,
            "setup_budget_admitted",
            &json!({"connectionId":profile.id(),"deadline":deadline}),
            &at,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }
    pub async fn is_setup_work(&self, owner: &str, work: &str) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_probe_setups WHERE owner_id=? AND work_id=?)").bind(owner).bind(work).fetch_one(&self.pool).await?)
    }
}
