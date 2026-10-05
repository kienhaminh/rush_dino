use std::collections::BTreeMap;

use rushdino_common::digest::sha256_hex;
use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::Row;

use crate::{
    engine::AgentEngine,
    learning_review_sources::{EpisodeRow, LearningSourcePrompt},
    learning_reviews::LearningEvidence,
};

impl AgentEngine {
    pub(super) async fn collect_learning_tool_sources(
        &self,
        run: &EpisodeRow,
        sources: &mut BTreeMap<String, LearningEvidence>,
        prompts: &mut Vec<LearningSourcePrompt>,
    ) -> Result<()> {
        let spans = sqlx::query(
            "WITH RECURSIVE children(id, depth) AS ( \
                SELECT span_id, 0 FROM trace_spans WHERE span_id=? AND trace_id=? \
                UNION ALL \
                SELECT s.span_id, c.depth+1 FROM trace_spans s JOIN children c ON s.parent_span_id=c.id \
                WHERE s.trace_id=? AND c.depth < 20 LIMIT 2000 \
             ) SELECT s.* FROM trace_spans s JOIN children c ON c.id=s.span_id \
             WHERE c.depth > 0 AND s.kind='tool_call' AND s.status IN ('ok','error') \
               AND (s.project_id IS NULL OR s.project_id IS ?) \
             ORDER BY s.started_at DESC, s.span_id DESC LIMIT 12",
        )
        .bind(&run.root_span_id)
        .bind(&run.trace_id)
        .bind(&run.trace_id)
        .bind(&run.project_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        for span in spans {
            let span_id: String = span.try_get("span_id")?;
            let attrs: Value = span
                .try_get::<Option<String>, _>("attributes_json")?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or(Value::Null);
            let outcome = json!({
                "name": span.try_get::<String, _>("name")?,
                "status": span.try_get::<String, _>("status")?,
                "failureClass": span.try_get::<Option<String>, _>("failure_class")?,
                "durationMs": span.try_get::<Option<i64>, _>("duration_ms")?,
            })
            .to_string();
            for (kind, raw) in [
                ("input", span.try_get::<Option<String>, _>("input_excerpt")?),
                (
                    "output",
                    span.try_get::<Option<String>, _>("output_excerpt")?,
                ),
                ("outcome", Some(outcome)),
            ] {
                let Some(raw) = raw.filter(|text| !text.trim().is_empty()) else {
                    continue;
                };
                let (source_text, limited) = self.tracer.redact_with_limit(&raw, 2400);
                let source_truncated = limited
                    || (kind != "outcome" && raw.chars().count() >= 2000)
                    || (kind == "output"
                        && attrs["resultBytes"]
                            .as_u64()
                            .is_some_and(|n| n > raw.len() as u64));
                let source_id = format!("span:{span_id}:{kind}");
                sources.insert(
                    source_id.clone(),
                    LearningEvidence {
                        run_id: run.run_id.clone(),
                        conversation_id: run.conversation_id.clone(),
                        project_id: run.project_id.clone(),
                        agent_id: span.try_get("agent_id")?,
                        span_id: Some(span_id.clone()),
                        source_kind: format!("tool_{kind}"),
                        epoch_id: span
                            .try_get::<Option<String>, _>("epoch_id")?
                            .unwrap_or_else(|| run.epoch_id.clone()),
                        source_id: source_id.clone(),
                        source_hash: sha256_hex(&source_text),
                        quote: String::new(),
                        source_text: source_text.clone(),
                        trace_id: Some(run.trace_id.clone()),
                        source_truncated,
                        background: run.background,
                    },
                );
                prompts.push(LearningSourcePrompt {
                    source_id,
                    source_text,
                    truncated: source_truncated,
                });
            }
        }
        Ok(())
    }
}
