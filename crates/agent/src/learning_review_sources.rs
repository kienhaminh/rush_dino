use std::collections::BTreeMap;

use chrono::{Duration, Utc};
use rushdino_common::{AppError, Result};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::{engine::AgentEngine, learning_reviews::LearningEvidence};

pub(crate) const MAX_REVIEW_EPISODES: usize = 20;
const SOURCE_MAX_BYTES: usize = 2400;
const EPOCH_MAX_BYTES: usize = 1800;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LearningEpisode {
    pub run_id: String,
    pub project_id: Option<String>,
    pub created_at: String,
    pub epoch_id: String,
    pub epoch_context: Value,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    pub sources: Vec<LearningSourcePrompt>,
    pub sources_truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LearningSourcePrompt {
    pub source_id: String,
    pub source_text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct LearningReviewCorpus {
    pub episodes: Vec<LearningEpisode>,
    pub sources: BTreeMap<String, LearningEvidence>,
    pub analyzed_episodes: usize,
    pub skipped_episodes: usize,
    pub corpus_hash: String,
}

pub(super) struct EpisodeRow {
    pub(super) run_id: String,
    pub(super) conversation_id: String,
    pub(super) project_id: Option<String>,
    agent_id: Option<String>,
    pub(super) background: bool,
    pub(super) root_span_id: String,
    input_text: Option<String>,
    output_text: Option<String>,
    pub(super) trace_id: String,
    completed_at: String,
    pub(super) epoch_id: String,
    epoch_digest: String,
    layers_json: String,
    agents_json: String,
}

impl AgentEngine {
    pub(crate) async fn collect_learning_review_corpus(
        &self,
        project_id: Option<&str>,
    ) -> Result<LearningReviewCorpus> {
        if let Some(project_id) = project_id {
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
                    .bind(project_id)
                    .fetch_one(self.pool.as_ref())
                    .await?;
            if !exists {
                return Err(AppError::NotFound(format!("project {project_id}")));
            }
        }
        let cutoff = (Utc::now() - Duration::days(30)).to_rfc3339();
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM runtime_runs r \
             JOIN conversations c ON c.id=r.conversation_id \
             LEFT JOIN runtime_run_projects rp ON rp.run_id=r.id \
             WHERE r.kind='assistant' AND r.state IN ('completed','failed') AND r.completed_at >= ? \
               AND (? IS NULL OR COALESCE(rp.project_id,c.project_id)=?)",
        )
        .bind(&cutoff)
        .bind(project_id)
        .bind(project_id)
        .fetch_one(self.pool.as_ref())
        .await?;

        let rows = sqlx::query(
            "SELECT DISTINCT r.id AS run_id, origin.id AS conversation_id, \
                    origin.source='background' AS background, \
                    COALESCE(rp.project_id,c.project_id) AS project_id, root.agent_id, \
                    root.span_id AS root_span_id, r.input_text, r.output_text, \
                    r.trace_id, r.completed_at, root.epoch_id, e.digest AS epoch_digest, \
                    e.layers_json, e.agents_json \
             FROM runtime_runs r \
             JOIN conversations c ON c.id=r.conversation_id \
             LEFT JOIN runtime_run_projects rp ON rp.run_id=r.id \
             JOIN conversations origin ON origin.id=COALESCE(rp.origin_conversation_id,c.id) \
             JOIN trace_spans root ON root.trace_id=r.trace_id \
               AND root.parent_span_id IS NULL AND root.kind='request' \
               AND root.status IN ('ok','error') AND root.conversation_id=origin.id \
               AND root.epoch_id IS NOT NULL \
               AND root.plan_id IS NULL AND root.node_attempt_id IS NULL AND root.cron_job_id IS NULL \
             JOIN prompt_epochs e ON e.id=root.epoch_id \
             WHERE r.kind='assistant' AND r.state IN ('completed','failed') AND r.completed_at >= ? \
               AND r.trace_id IS NOT NULL \
               AND (? IS NULL OR COALESCE(rp.project_id,c.project_id)=?) \
               AND origin.owner_id='local' AND origin.kind='user' \
               AND origin.source IN ('desktop','telegram','background') \
               AND (origin.source IN ('desktop','background') OR EXISTS ( \
                    SELECT 1 FROM telegram_chat_bindings b WHERE b.conversation_id=origin.id)) \
               AND NOT EXISTS (SELECT 1 FROM telegram_group_bindings g WHERE g.conversation_id=origin.id) \
               AND ((rp.run_id IS NULL AND root.name='request' AND root.agent_id IS NULL \
                    AND (root.project_id IS NULL OR root.project_id=c.project_id) \
                    AND (r.source IS NULL OR r.source=c.source \
                         OR (c.source='background' AND r.source='ui_action'))) \
                 OR (rp.run_id IS NOT NULL AND r.source='project_pm' AND c.kind='agent' \
                    AND c.id=rp.agent_id AND root.name='Project PM' \
                    AND (origin.id='desktop' \
                         OR (origin.source='background' AND origin.project_id=rp.project_id)) \
                    AND root.agent_id=rp.agent_id AND root.project_id=rp.project_id \
                    AND EXISTS (SELECT 1 FROM project_pm pm WHERE pm.project_id=rp.project_id AND pm.agent_id=rp.agent_id) \
                    AND EXISTS (SELECT 1 FROM project_requests pr WHERE pr.run_id=r.id))) \
               AND ((r.input_text IS NOT NULL AND length(trim(r.input_text)) > 0) \
                    OR (r.output_text IS NOT NULL AND length(trim(r.output_text)) > 0)) \
             ORDER BY r.completed_at DESC, r.id DESC LIMIT ?",
        )
        .bind(&cutoff)
        .bind(project_id)
        .bind(project_id)
        .bind(MAX_REVIEW_EPISODES as i64)
        .fetch_all(self.pool.as_ref())
        .await?;

        let mut episodes = Vec::new();
        let mut sources = BTreeMap::new();
        let mut epochs: BTreeMap<String, Value> = BTreeMap::new();
        let mut hash_parts = Vec::new();
        for row in rows {
            let row = EpisodeRow {
                run_id: row.try_get("run_id")?,
                project_id: row.try_get("project_id")?,
                agent_id: row.try_get("agent_id")?,
                background: row.try_get("background")?,
                root_span_id: row.try_get("root_span_id")?,
                conversation_id: row.try_get("conversation_id")?,
                input_text: row.try_get("input_text")?,
                output_text: row.try_get("output_text")?,
                trace_id: row.try_get("trace_id")?,
                completed_at: row.try_get("completed_at")?,
                epoch_id: row.try_get("epoch_id")?,
                epoch_digest: row.try_get("epoch_digest")?,
                layers_json: row.try_get("layers_json")?,
                agents_json: row.try_get("agents_json")?,
            };
            let epoch_context = if let Some(context) = epochs.get(&row.epoch_id) {
                context.clone()
            } else {
                let (Ok(layers), Ok(agents)) = (
                    serde_json::from_str::<Value>(&row.layers_json),
                    serde_json::from_str::<Value>(&row.agents_json),
                ) else {
                    continue;
                };
                let raw = json!({"layers": layers, "agents": agents}).to_string();
                let (context, truncated) = bounded_redacted(&self.tracer, &raw, EPOCH_MAX_BYTES);
                let context = json!({"snapshot": context, "truncated": truncated});
                epochs.insert(row.epoch_id.clone(), context.clone());
                context
            };
            let mut prompt_sources = Vec::new();
            for (kind, content) in [
                ("input", row.input_text.as_ref()),
                ("output", row.output_text.as_ref()),
            ] {
                let Some(content) = content.filter(|text| !text.trim().is_empty()) else {
                    continue;
                };
                let (source_text, source_truncated) =
                    bounded_redacted(&self.tracer, content, SOURCE_MAX_BYTES);
                if source_text.trim().is_empty() {
                    continue;
                }
                let source_id = format!("run:{}:{kind}", row.run_id);
                let evidence = LearningEvidence {
                    project_id: row.project_id.clone(),
                    agent_id: row.agent_id.clone(),
                    span_id: None,
                    source_kind: "run".into(),
                    run_id: row.run_id.clone(),
                    conversation_id: row.conversation_id.clone(),
                    epoch_id: row.epoch_id.clone(),
                    source_id: source_id.clone(),
                    source_hash: sha256(&source_text),
                    quote: String::new(),
                    source_text: source_text.clone(),
                    trace_id: Some(row.trace_id.clone()),
                    source_truncated,
                    background: row.background,
                };
                sources.insert(source_id.clone(), evidence);
                prompt_sources.push(LearningSourcePrompt {
                    source_id,
                    source_text,
                    truncated: source_truncated,
                });
            }
            self.collect_learning_tool_sources(&row, &mut sources, &mut prompt_sources)
                .await?;
            for source in &prompt_sources {
                hash_parts.push((source.source_id.clone(), sha256(&source.source_text)));
            }
            if prompt_sources.is_empty() {
                continue;
            }
            hash_parts.push((format!("epoch:{}", row.epoch_id), row.epoch_digest));
            episodes.push(LearningEpisode {
                project_id: row.project_id,
                run_id: row.run_id,
                created_at: row.completed_at,
                epoch_id: row.epoch_id,
                epoch_context,
                background: row.background,
                sources: prompt_sources,
                sources_truncated: false,
            });
        }
        let skipped_episodes = usize::try_from(total)
            .unwrap_or_default()
            .saturating_sub(episodes.len());
        let corpus_hash = sha256(
            &serde_json::to_string(&(project_id, total, hash_parts))
                .map_err(|error| AppError::Agent(format!("learning review corpus: {error}")))?,
        );
        Ok(LearningReviewCorpus {
            analyzed_episodes: episodes.len(),
            skipped_episodes,
            episodes,
            sources,
            corpus_hash,
        })
    }
}

fn bounded_redacted(
    redactor: &crate::tracing::TraceStore,
    text: &str,
    max_bytes: usize,
) -> (String, bool) {
    redactor.redact_with_limit(text, max_bytes)
}

pub(crate) fn sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
