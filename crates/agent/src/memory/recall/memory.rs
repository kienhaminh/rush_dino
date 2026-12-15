//! Memory search (ADR 0048, 0049): the Memory records dreams distilled in the scopes the turn may
//! recall, and the Observations they have not consolidated yet. No Memory file is read.

use serde_json::{json, Value};
use sqlx::Row;

use rushdino_common::{AppError, Result};

use crate::{
    agent_task_memory::AgentTaskMemory,
    caller::Turn,
    memory_scope::RecallScopes,
    observations::ObservationStore,
    pinned_instructions::{PinnedInstructions, DEFAULT_BUDGET_CHARS},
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
                    "sourceId": observation.source_id,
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
            crate::memory::derived_records::search_memory(pool, query, limit, &scopes.keys())
                .await?
                .into_iter()
                .map(|record| {
                    json!({
                        "id": record.id,
                        "text": record.text,
                        "subject": record.subject,
                        "attribute": record.attribute,
                        "memoryScope": record.memory_scope,
                        "conditions": record.conditions,
                        "qualifiers": record.qualifiers,
                        "tier": record.tier,
                        "evidence": record.evidence,
                        "updatedAt": record.updated_at
                    })
                })
                .collect(),
        )
    }

    /// Search sources independently: a damaged store does not hide other results.
    pub async fn run(&self, context: &ToolExecutionContext, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
        let limit = args
            .get("maxResults")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_MAX_RESULTS)
            .clamp(1, 50);
        let pool = self.observations.pool();
        let actor = context.actor_or_main();
        let scopes = RecallScopes::for_turn(pool, actor, context.mission_id.as_deref()).await;
        let personal = crate::channel_turn::channel_of_context(context).is_none()
            && context.telegram_card_dm_id.is_none();
        let self_allowed = personal && context.turn != Turn::Background;
        let mut errors = Vec::new();
        // Outside-channel turns may use portable lessons and shared guidance, but not
        // workspace Memory or the private sources that produced those lessons.
        let (memory, observations) = if personal {
            (
                part(
                    "memory",
                    self.records(&scopes, query, limit).await,
                    &mut errors,
                ),
                part(
                    "observations",
                    self.observations(&scopes, query, limit).await,
                    &mut errors,
                ),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let guidance = part(
            "guidance",
            crate::memory::derived_records::search_guidance(
                pool,
                query,
                limit,
                &scopes.keys(),
                actor,
                personal,
            )
            .await,
            &mut errors,
        );
        for item in &guidance {
            let hash = rushdino_common::digest::sha256_hex(item.text.as_bytes());
            crate::memory::exposure::record(pool, actor, "guidance", &item.id, &hash).await;
        }
        let lessons = part(
            "lessons",
            self.lessons(actor, query, limit, personal).await,
            &mut errors,
        );
        let pins = if personal {
            part(
                "instructions",
                async {
                    Ok(PinnedInstructions::new(pool.clone(), DEFAULT_BUDGET_CHARS)
                        .active()
                        .await?
                        .into_iter()
                        .filter(|pin| {
                            (pin.scope_owner.is_empty() || pin.scope_owner == actor)
                                && matches_query(query, &format!("{} {}", pin.text, pin.attribute))
                        })
                        .take(limit)
                        .collect::<Vec<_>>())
                }
                .await,
                &mut errors,
            )
        } else {
            Vec::new()
        };
        let (notes, rules, tasks) = if self_allowed {
            let notes = part(
                "self_notes",
                async {
                    Ok(AgentTaskMemory::new(pool.clone())
                        .current_seat_note(actor)
                        .await?
                        .filter(|note| matches_query(query, &note.text)))
                }
                .await,
                &mut errors,
            );
            let rules = part("self_rules", async {
                let row: Option<(String, String)> = sqlx::query_as(
                    "SELECT text, updated_at FROM bot_self_rules WHERE bot_id=?1")
                    .bind(actor).fetch_optional(pool.as_ref()).await?;
                Ok(row.filter(|(text, _)| matches_query(query, text))
                    .map(|(text, updated_at)| json!({"text": text, "source": "self", "updatedAt": updated_at})))
            }.await, &mut errors);
            let tasks = part("tasks", self.tasks(actor, query, limit).await, &mut errors);
            (notes, rules, tasks)
        } else {
            (None, None, Vec::new())
        };
        let self_state = if self_allowed {
            json!({"notes": notes, "selfRules": rules})
        } else {
            Value::Null
        };
        Ok(
            json!({"query": query, "memory": memory, "observations": observations,
            "guidance": guidance, "lessons": lessons, "instructions": pins,
            "self": self_state, "tasks": tasks, "errors": errors})
            .to_string(),
        )
    }

    async fn lessons(
        &self,
        actor: &str,
        query: &str,
        limit: usize,
        include_sources: bool,
    ) -> Result<Vec<Value>> {
        let pool = self.observations.pool();
        let lessons = crate::memory::experience::search(pool, actor, query, limit).await?;
        if lessons.is_empty() {
            return Ok(Vec::new());
        }
        if !include_sources {
            return Ok(lessons
                .into_iter()
                .map(|lesson| json!({"lesson": lesson}))
                .collect());
        }
        let encoded =
            serde_json::to_string(&lessons).map_err(|e| AppError::Agent(e.to_string()))?;
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT lesson, request_id FROM bot_experience_processed WHERE bot_id=?1 \
             AND lesson IN (SELECT value FROM json_each(?2)) ORDER BY request_id",
        )
        .bind(actor)
        .bind(encoded)
        .fetch_all(pool.as_ref())
        .await?;
        Ok(lessons
            .into_iter()
            .map(|lesson| {
                let ids: Vec<&str> = rows
                    .iter()
                    .filter(|(text, _)| text.eq_ignore_ascii_case(&lesson))
                    .map(|(_, id)| id.as_str())
                    .collect();
                json!({"lesson": lesson, "requestIds": ids})
            })
            .collect())
    }

    async fn tasks(&self, actor: &str, query: &str, limit: usize) -> Result<Vec<Value>> {
        let rows = sqlx::query("SELECT id, mission_id, space_id, task, outcome, created_at FROM bot_task_log WHERE bot_id=?1 ORDER BY id DESC LIMIT 100")
            .bind(actor).fetch_all(self.observations.pool().as_ref()).await?;
        Ok(rows.into_iter().filter_map(|row| {
            let task: String = row.get("task");
            let outcome: String = row.get("outcome");
            matches_query(query, &format!("{task} {outcome}")).then(|| json!({
                "id": row.get::<i64, _>("id"), "missionId": row.get::<Option<String>, _>("mission_id"),
                "spaceId": row.get::<Option<String>, _>("space_id"), "task": task, "outcome": outcome,
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }).take(limit).collect())
    }
}

fn part<T: Default>(name: &str, result: Result<T>, errors: &mut Vec<String>) -> T {
    result.unwrap_or_else(|error| {
        tracing::warn!(%error, part = name, "memory search could not read a part");
        errors.push(name.to_owned());
        T::default()
    })
}

fn matches_query(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| term.chars().count() >= 2)
        .take(8)
        .any(|term| text.contains(&term.to_lowercase()))
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
