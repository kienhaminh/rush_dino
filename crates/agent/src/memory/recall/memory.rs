//! Operator memory search: the notes and instructions Main can use in this conversation.

use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    caller::TurnAuthority,
    pinned_instructions::{PinnedInstructions, DEFAULT_BUDGET_CHARS},
    runtime_context::ToolExecutionContext,
};

const DEFAULT_MAX_RESULTS: usize = 6;
const SEARCH_MEMORY_SOFT_BUDGET_CHARS: usize = 6_000;

pub struct MemoryRecall {
    pool: Arc<SqlitePool>,
}

impl MemoryRecall {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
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
        let pool = &self.pool;
        let actor = context.actor();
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
    let trim_order = ["instructions", "lessons"];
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
