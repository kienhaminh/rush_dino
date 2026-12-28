//! Memory search (ADR 0048, 0049): the Memory records dreams distilled in the scopes the turn may
//! recall, and the Observations they have not consolidated yet. No Memory file is read.

use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    caller::TurnAuthority,
    memory_scope::RecallScopes,
    observations::ObservationStore,
    pinned_instructions::{PinnedInstructions, DEFAULT_BUDGET_CHARS},
    runtime_context::ToolExecutionContext,
};

const DEFAULT_MAX_RESULTS: usize = 6;
const SEARCH_MEMORY_SOFT_BUDGET_CHARS: usize = 6_000;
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
        let actor = context.actor();
        let scopes = RecallScopes::for_turn_with_conversation(
            pool,
            actor,
            context.mission_id.as_deref(),
            context.conversation_id.as_deref(),
        )
        .await;
        if crate::channel_turn::channel_of_context(context).is_some()
            || context.telegram_card_dm_id.is_some()
            || context.channel_group
            || context.turn == TurnAuthority::Background
            || context
                .conversation_id
                .as_deref()
                .and_then(crate::groups::wakes::group_of_conversation)
                .is_some()
        {
            return Err(AppError::forbidden(
                "memory_scope",
                "Operator search is not available here",
            ));
        }
        let mut errors = Vec::new();
        let memory = part(
            "memory",
            self.records(&scopes, query, limit).await,
            &mut errors,
        );
        let observations = part(
            "observations",
            self.observations(&scopes, query, limit).await,
            &mut errors,
        );
        let guidance = part(
            "guidance",
            crate::memory::derived_records::search_guidance(
                pool,
                query,
                limit,
                &scopes.keys(),
                actor,
                true,
            )
            .await,
            &mut errors,
        );
        for item in &guidance {
            let hash = rushdino_common::digest::sha256_hex(item.text.as_bytes());
            crate::memory::exposure::record(pool, actor, "guidance", &item.id, &hash).await;
        }
        let keys = crate::memory::unified::turn_scopes(
            pool,
            actor,
            context.mission_id.as_deref(),
            context.conversation_id.as_deref().unwrap_or_default(),
            true,
        )
        .await;
        let items = part(
            "lessons",
            crate::memory::unified::search(pool, &keys, query, limit).await,
            &mut errors,
        );
        let lessons: Vec<_> = items
            .into_iter()
            .filter(|item| item.kind == "lesson")
            .collect();
        let pins = part(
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
        );
        let mut payload = json!({
            "query": query,
            "memory": memory,
            "observations": observations,
            "guidance": guidance,
            "lessons": lessons,
            "instructions": pins,

            "errors": errors
        });
        enforce_soft_budget(&mut payload, SEARCH_MEMORY_SOFT_BUDGET_CHARS);
        Ok(payload.to_string())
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

fn enforce_soft_budget(payload: &mut Value, max_chars: usize) {
    let trim_order = [
        "instructions",
        "lessons",
        "observations",
        "guidance",
        "memory",
    ];
    while payload.to_string().len() > max_chars {
        let mut trimmed_any = false;
        for key in trim_order {
            if payload.to_string().len() <= max_chars {
                break;
            }
            if let Some(arr) = payload.get_mut(key).and_then(Value::as_array_mut) {
                if arr.len() > 1 {
                    arr.pop();
                    trimmed_any = true;
                }
            }
        }
        if !trimmed_any {
            break;
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
