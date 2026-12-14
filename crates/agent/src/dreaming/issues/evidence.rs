//! Read-only checks. The model can select a check, never a bot, scope, SQL query or trace ID.
use std::sync::Arc;

use rushdino_common::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use crate::{dreaming::routing, observations::ObservationStore};

#[derive(sqlx::FromRow)]
pub(super) struct Issue {
    pub id: String,
    pub agent_id: String,
    pub detector: String,
    pub tasks: i64,
    pub occurrences: i64,
    pub priority: i64,
    pub attempts: i64,
    pub steps_json: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Check {
    InspectTask,
    InspectTrace,
    FindSimilarTasks,
    CompareOutcomes,
    InspectGuidance,
    InspectLearningHistory,
    FindRelatedIssues,
    ValidateHypothesis,
}

pub(super) struct Brief {
    pub input: Value,
    pub sources: Vec<String>,
    traces: String,
}

impl Issue {
    pub async fn brief(&self, pool: &Arc<SqlitePool>) -> Result<Brief> {
        let rows = sqlx::query(
            "SELECT t.trace_ids,t.observation_ids,t.status,t.feedback,t.duration_ms,t.total_tokens,
                    t.cost_micro_usd,s.occurrences
             FROM dream_issues i JOIN dream_task_signals s ON s.detector=i.detector AND s.signature=i.signature
             JOIN dream_tasks t ON t.task_id=s.task_id AND t.agent_id=i.agent_id
               AND coalesce(t.model,'')=i.model AND coalesce(t.cohort,'')=i.cohort
             WHERE i.id=?1 ORDER BY t.ended_at DESC,t.task_id LIMIT 5"
        ).bind(&self.id).fetch_all(&**pool).await?;
        let mut traces = Vec::new();
        let mut ids = Vec::new();
        let mut cases = Vec::new();
        for row in rows {
            traces.extend(
                serde_json::from_str::<Vec<String>>(row.get("trace_ids")).unwrap_or_default(),
            );
            ids.extend(
                serde_json::from_str::<Vec<String>>(row.get("observation_ids")).unwrap_or_default(),
            );
            cases.push(json!({
                "outcome":row.get::<String,_>("status"), "feedback":row.get::<String,_>("feedback"),
                "tokens":row.get::<Option<i64>,_>("total_tokens"),"ms":row.get::<Option<i64>,_>("duration_ms"),
                "micro_usd":row.get::<Option<i64>,_>("cost_micro_usd"),"events":row.get::<i64,_>("occurrences")
            }));
        }
        let eligible: Vec<String> = sqlx::query_scalar(
            "SELECT o.id FROM shareable_observations o WHERE o.id IN (SELECT value FROM json_each(?1))
             AND o.provenance IN ('user','system') ORDER BY o.sequence DESC LIMIT 6")
            .bind(json!(ids).to_string()).fetch_all(&**pool).await?;
        let mut labels = serde_json::Map::new();
        let mut sources = Vec::new();
        for obs in ObservationStore::new(pool.clone())
            .by_ids(&eligible)
            .await?
        {
            if routing::observation_owner(pool, &obs).await?.as_deref() != Some(&self.agent_id) {
                continue;
            }
            sources.push(obs.id);
            labels.insert(
                format!("e{}", sources.len()),
                json!({
                    "kind":obs.kind.as_str(),"speaker":obs.provenance.as_str(),
                    "text":obs.content.chars().take(300).collect::<String>()
                }),
            );
        }
        let suggestions = match self.detector.as_str() {
            "correction" => ["inspect_guidance", "inspect_learning_history"],
            "tool_failure" | "repeated_tool_call" | "discovery" | "repeated_read" => {
                ["inspect_trace", "compare_outcomes"]
            }
            "exploration" => ["inspect_task", "find_related_issues"],
            _ => ["validate_hypothesis", "find_similar_tasks"],
        };
        Ok(Brief {
            input: json!({"signal":self.detector,"priority":self.priority,"affected_tasks":self.tasks,
                "events":self.occurrences,"cases":cases,"evidence":labels,"suggested_checks":suggestions}),
            sources,
            traces: json!(traces).to_string(),
        })
    }

    pub async fn check(&self, pool: &SqlitePool, brief: &Brief, check: Check) -> Result<Value> {
        // Keep argument text, file names, outside senders and raw trace excerpts out of the review.
        let values: Vec<String> = match check {
            Check::InspectTask => sqlx::query_scalar(
                "SELECT json_object('signal',s.detector,'events',sum(s.occurrences),'tasks',count(DISTINCT s.task_id))
                 FROM dream_task_signals s JOIN dream_tasks t USING(task_id)
                 WHERE t.agent_id=?1 AND t.task_id IN (SELECT value FROM json_each(?2))
                 GROUP BY s.detector ORDER BY 1 LIMIT 12")
                .bind(&self.agent_id).bind(&brief.traces).fetch_all(pool).await?,
            Check::InspectTrace => sqlx::query_scalar(
                "SELECT json_object('tool',substr(name,1,64),'outcome',status,'ms',duration_ms)
                 FROM trace_spans WHERE agent_id=?1 AND trace_id IN (SELECT value FROM json_each(?2))
                 AND kind='tool_call' ORDER BY started_at DESC LIMIT 12")
                .bind(&self.agent_id).bind(&brief.traces).fetch_all(pool).await?,
            Check::FindSimilarTasks => sqlx::query_scalar(
                "SELECT json_object('outcome',t.status,'tokens',t.total_tokens,'ms',t.duration_ms,'feedback',t.feedback)
                 FROM dream_issues i JOIN dream_tasks t USING(agent_id,model,cohort)
                 WHERE i.id=?1 AND NOT EXISTS(SELECT 1 FROM dream_task_signals s WHERE s.task_id=t.task_id
                    AND s.detector=i.detector AND s.signature=i.signature)
                 ORDER BY t.ended_at DESC LIMIT 5").bind(&self.id).fetch_all(pool).await?,
            Check::CompareOutcomes | Check::ValidateHypothesis => {
                // Validate the specific hypothesis that flagged tasks have more failures or cost.
                let group = if check==Check::CompareOutcomes {"outcome"} else {"flagged"};
                sqlx::query_scalar(&format!(
                    "WITH peers AS (SELECT t.status outcome,t.total_tokens,t.cost_micro_usd,
                            EXISTS(SELECT 1 FROM dream_task_signals s WHERE s.task_id=t.task_id
                                AND s.detector=i.detector AND s.signature=i.signature) flagged
                       FROM dream_issues i JOIN dream_tasks t USING(agent_id,model,cohort)
                       WHERE i.id=?1 ORDER BY t.ended_at DESC LIMIT 100)
                     SELECT json_object('{group}',{group},'n',count(*),'flags',sum(flagged),
                       'failures',sum(outcome='failed'),'mean_tokens',round(avg(total_tokens)),
                       'mean_micro_usd',round(avg(cost_micro_usd))) FROM peers GROUP BY {group}"))
                    .bind(&self.id).fetch_all(pool).await?
            }
            Check::InspectGuidance => sqlx::query_scalar(
                "SELECT json_object('issue',substr(r.issue,1,80),'rule',substr(r.text,1,200)) FROM derived_records r
                 WHERE kind='guidance' AND status='active' AND target=?1
                 AND NOT EXISTS (SELECT 1 FROM json_each(r.evidence_json) e WHERE NOT EXISTS
                    (SELECT 1 FROM shareable_observations o WHERE o.id=e.value))
                 ORDER BY r.updated_at DESC LIMIT 4")
                .bind(if self.agent_id == rushdino_common::bot_identity::main_id(pool).await? { "main".to_owned() } else { crate::dreaming::sim::target_scope_for_bot(&self.agent_id) }).fetch_all(pool).await?,
            Check::InspectLearningHistory => sqlx::query_scalar(
                "SELECT json_object('verdict',r.verdict,'checks',json(r.steps_json),'date',substr(r.created_at,1,10))
                 FROM dream_reviews r WHERE r.issue_id=?1 AND r.verdict!='deferred'
                 ORDER BY r.created_at DESC LIMIT 5").bind(&self.id).fetch_all(pool).await?,
            Check::FindRelatedIssues => sqlx::query_scalar(
                "SELECT json_object('signal',r.detector,'status',r.status,'tasks',r.tasks)
                 FROM dream_issues i JOIN dream_issues r USING(agent_id,model,cohort)
                 WHERE i.id=?1 AND r.id<>i.id ORDER BY r.priority,r.updated_at DESC LIMIT 6")
                .bind(&self.id).fetch_all(pool).await?,
        };
        Ok(Value::Array(
            values
                .iter()
                .filter_map(|v| serde_json::from_str(v).ok())
                .collect(),
        ))
    }
}
