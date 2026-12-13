//! Shared Dream model tracing and stage usage reporting.
use std::future::Future;

use rushdino_common::{models::Role, Result};
use rushdino_providers::{
    types::{ChatRequest, ChatResponse},
    Provider,
};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use crate::tracing::{hooks::prefix_digest, traced, Purpose};

tokio::task_local! { static PROPOSAL: String; }

pub(super) async fn with_proposal<F: Future>(id: &str, future: F) -> F::Output {
    PROPOSAL.scope(id.to_owned(), future).await
}

pub(crate) fn proposal_id() -> Option<String> {
    PROPOSAL.try_with(Clone::clone).ok()
}

tokio::task_local! { static ISSUE: String; }
tokio::task_local! { static CALL: (String, Option<String>); }

/// Associate nested Dream calls with an issue, including asynchronous validation.
pub async fn with_issue<F: Future>(issue: &str, future: F) -> F::Output {
    ISSUE.scope(issue.to_owned(), future).await
}

pub(crate) fn attributes() -> Option<(String, Option<String>)> {
    CALL.try_with(Clone::clone).ok()
}

fn prepare(mut request: ChatRequest, stage: &str) -> ChatRequest {
    if request.prompt_cache_key.is_none() {
        let digest = prefix_digest(&request);
        let key = rushdino_common::digest::sha256_hex(format!("{stage}\0{digest}").as_bytes());
        request.prompt_cache_key = Some(format!("dream-{}", &key[..58]));
    }
    // Anthropic's transport maps this to a system cache breakpoint; other providers ignore it.
    if let Some(system) = request.messages.iter_mut().find(|m| m.role == Role::System) {
        system.cache_breakpoint = Some(true);
    }
    request
}

/// Call a Dream stage with a stable cache key and per-call trace attribution.
pub async fn chat(
    provider: &Provider,
    request: ChatRequest,
    stage: &str,
    issue: Option<&str>,
) -> Result<ChatResponse> {
    let issue = issue
        .map(str::to_owned)
        .or_else(|| ISSUE.try_with(Clone::clone).ok());
    CALL.scope(
        (stage.to_owned(), issue),
        Box::pin(traced::chat(
            provider,
            prepare(request, stage),
            Purpose::Dreaming,
            None,
        )),
    )
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageUsage {
    pub stage: String,
    pub issue_id: Option<String>,
    pub model: String,
    pub calls: i64,
    pub tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub prompt_tokens: Option<i64>,
    pub cost_usd: Option<f64>,
}

/// Aggregate the original spans; absent usage and unknown costs remain unknown.
pub async fn stages(pool: &SqlitePool, trace_id: &str) -> Result<Vec<StageUsage>> {
    let rows = sqlx::query(
        "SELECT COALESCE(json_extract(attributes_json,'$.dreamStage'),'unassigned') AS stage,
                json_extract(attributes_json,'$.dreamIssue') AS issue_id,
                COALESCE(model,'') AS model, COUNT(*) AS calls,
                CASE WHEN COUNT(prompt_tokens + completion_tokens)=COUNT(*)
                     THEN SUM(prompt_tokens + completion_tokens) END AS tokens,
                CASE WHEN COUNT(cache_read_tokens)=COUNT(*) THEN SUM(cache_read_tokens) END AS cache_read_tokens,
                CASE WHEN COUNT(cache_write_tokens)=COUNT(*) THEN SUM(cache_write_tokens) END AS cache_write_tokens,
                CASE WHEN COUNT(prompt_tokens)=COUNT(*) THEN SUM(prompt_tokens) END AS prompt_tokens,
                CASE WHEN COUNT(cost_micro_usd)=COUNT(*) THEN SUM(cost_micro_usd)/1000000.0 END AS cost_usd
         FROM trace_spans WHERE trace_id=?1 AND kind='llm_call'
         GROUP BY stage, issue_id, model ORDER BY stage, issue_id, model")
        .bind(trace_id).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|row| StageUsage {
            stage: row.get("stage"),
            issue_id: row.get("issue_id"),
            model: row.get("model"),
            calls: row.get("calls"),
            tokens: row.get("tokens"),
            cache_read_tokens: row.get("cache_read_tokens"),
            cache_write_tokens: row.get("cache_write_tokens"),
            prompt_tokens: row.get("prompt_tokens"),
            cost_usd: row.get("cost_usd"),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::models::Message;

    fn request(system: &str, user: &str) -> ChatRequest {
        ChatRequest {
            messages: vec![
                Message::new("s", Role::System, system),
                Message::new("u", Role::User, user),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn cache_key_tracks_stage_and_stable_prefix_not_input() {
        let a = prepare(request("instructions", "one"), "gather");
        let b = prepare(request("instructions", "two"), "gather");
        assert_eq!(a.prompt_cache_key, b.prompt_cache_key);
        assert_eq!(a.prompt_cache_key.as_ref().unwrap().len(), 64);
        assert_ne!(
            a.prompt_cache_key,
            prepare(request("instructions", "one"), "judge").prompt_cache_key
        );
        assert_ne!(
            a.prompt_cache_key,
            prepare(request("changed", "one"), "gather").prompt_cache_key
        );
        assert_eq!(a.messages[0].cache_breakpoint, Some(true));
        assert_eq!(a.messages[1].cache_breakpoint, None);
    }

    #[tokio::test]
    async fn issue_scope_is_restored_after_nested_calls() {
        assert!(ISSUE.try_with(Clone::clone).is_err());
        with_issue("outer", async {
            assert_eq!(ISSUE.try_with(Clone::clone).unwrap(), "outer");
            with_issue("inner", async {
                assert_eq!(ISSUE.try_with(Clone::clone).unwrap(), "inner");
            })
            .await;
            assert_eq!(ISSUE.try_with(Clone::clone).unwrap(), "outer");
        })
        .await;
        assert!(ISSUE.try_with(Clone::clone).is_err());
    }

    #[tokio::test]
    async fn aggregates_stage_issue_model_and_preserves_unknown_cost() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE trace_spans (trace_id TEXT, kind TEXT, attributes_json TEXT, model TEXT, prompt_tokens INTEGER, completion_tokens INTEGER, cache_read_tokens INTEGER, cache_write_tokens INTEGER, cost_micro_usd INTEGER)").execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO trace_spans VALUES ('t','llm_call','{\"dreamStage\":\"judge\",\"dreamIssue\":\"i1\"}','m',100,10,60,4,100), ('t','llm_call','{\"dreamStage\":\"judge\",\"dreamIssue\":\"i1\"}','m',20,5,10,0,NULL), ('t','llm_call','{}','other',NULL,NULL,NULL,NULL,NULL), ('other','llm_call','{}','m',1,1,0,0,1)").execute(&pool).await.unwrap();
        let rows = stages(&pool, "t").await.unwrap();
        assert_eq!(rows.len(), 2);
        let judge = rows.iter().find(|r| r.stage == "judge").unwrap();
        assert_eq!(
            (
                judge.issue_id.as_deref(),
                judge.calls,
                judge.tokens,
                judge.cache_read_tokens,
                judge.prompt_tokens,
                judge.cost_usd
            ),
            (Some("i1"), 2, Some(135), Some(70), Some(120), None)
        );
        let legacy = rows.iter().find(|r| r.stage == "unassigned").unwrap();
        assert_eq!((legacy.tokens, legacy.cost_usd), (None, None));
        sqlx::query("INSERT INTO trace_spans VALUES ('t','llm_call','{\"dreamStage\":\"judge\",\"dreamIssue\":\"i1\"}','m',NULL,NULL,NULL,NULL,NULL)")
            .execute(&pool).await.unwrap();
        let rows = stages(&pool, "t").await.unwrap();
        let judge = rows.iter().find(|r| r.stage == "judge").unwrap();
        assert_eq!(
            (
                judge.tokens,
                judge.prompt_tokens,
                judge.cache_read_tokens,
                judge.cache_write_tokens
            ),
            (None, None, None, None)
        );
    }
}
