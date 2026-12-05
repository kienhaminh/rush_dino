//! Memory search (ADR 0048, 0049): the Memory records dreams distilled in the scopes the turn may
//! recall, and the Observations they have not consolidated yet. No Memory file is read.

use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    memory_scope::RecallScopes,
    observations::ObservationStore,
    runtime_context::ToolExecutionContext,
};

const DEFAULT_MAX_RESULTS: usize = 10;

pub struct MemoryRecall {
    observations: ObservationStore,
}

impl MemoryRecall {
    pub fn new(observations: ObservationStore) -> Self {
        Self { observations }
    }

    /// Unconsolidated Observations that share a query term in `scopes`.
    async fn observations(
        &self,
        scopes: &RecallScopes,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        Ok(self
            .observations
            .search_unconsolidated(query, limit, scopes)
            .await?
            .into_iter()
            .map(|observation| {
                json!({
                    "id": observation.id,
                    "content": observation.content,
                    "provenance": observation.provenance,
                    "kind": observation.kind,
                    "evidence": observation.evidence,
                    "createdAt": observation.created_at,
                    "unconsolidated": true
                })
            })
            .collect())
    }

    /// Active Memory records in the scopes `context` may recall.
    async fn records(
        &self,
        scopes: &RecallScopes,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let pool = self.observations.pool();
        Ok(
            crate::dreaming::records::search_memory(pool, query, limit, &scopes.keys())
                .await?
                .into_iter()
                .map(|record| {
                    json!({
                        "id": record.id,
                        "text": record.text,
                        "subject": record.subject,
                        "attribute": record.attribute,
                        "tier": record.tier,
                        "evidence": record.evidence,
                        "updatedAt": record.updated_at
                    })
                })
                .collect(),
        )
    }

    /// A part that must not hide the rest when its store cannot be read.
    fn or_empty(part: &str, result: Result<Vec<Value>>) -> Vec<Value> {
        result.unwrap_or_else(|error| {
            tracing::warn!(%error, part, "memory search could not read a part");
            Vec::new()
        })
    }

    /// Searches Memory.
    pub async fn run(&self, context: &ToolExecutionContext, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
        let max_results = args
            .get("maxResults")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_MAX_RESULTS)
            .clamp(1, 50);
        let pool = self.observations.pool();
        let scopes =
            RecallScopes::for_turn(pool, &context.actor_id, context.mission_id.as_deref()).await;
        let result = json!({
            "query": query,
            "memory": Self::or_empty("memory", self.records(&scopes, query, max_results).await),
            "observations": Self::or_empty(
                "observations",
                self.observations(&scopes, query, max_results).await,
            ),
        });
        serde_json::to_string_pretty(&result).map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
