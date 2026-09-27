use std::sync::Arc;

use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use rushdino_common::{config::KnowledgeGraphConfig, jev::JevClient, Result};
use rushdino_providers::Provider;

use crate::{
    extractor::extract_triples,
    models::{FactScope, GraphFact, IngestStats},
    repository::KnowledgeGraphRepository,
};

#[derive(Clone)]
pub struct KnowledgeGraphService {
    repository: Arc<KnowledgeGraphRepository>,
    provider: Arc<Provider>,
    config: KnowledgeGraphConfig,
    jev: Option<Arc<JevClient>>,
    chat_hook: Option<crate::ChatHook>,
}

impl KnowledgeGraphService {
    pub fn new(pool: SqlitePool, provider: Arc<Provider>, config: KnowledgeGraphConfig) -> Self {
        Self {
            repository: Arc::new(KnowledgeGraphRepository::new(pool)),
            provider,
            config,
            jev: None,
            chat_hook: None,
        }
    }

    pub fn with_chat_hook(mut self, hook: crate::ChatHook) -> Self {
        self.chat_hook = Some(hook);
        self
    }

    pub fn with_jev(mut self, jev: Arc<JevClient>) -> Self {
        self.jev = Some(jev);
        self
    }

    pub fn config(&self) -> &KnowledgeGraphConfig {
        &self.config
    }

    pub async fn ingest_text(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        project_id: Option<&str>,
    ) -> Result<IngestStats> {
        let mut stats = IngestStats {
            scanned: 1,
            ingested: 0,
            skipped: 0,
            failed: 0,
        };

        if !self.config.enabled {
            stats.skipped = 1;
            return Ok(stats);
        }

        let trimmed = text.trim();
        if trimmed.is_empty() {
            stats.skipped = 1;
            return Ok(stats);
        }

        let clipped = truncate_text(trimmed, self.config.max_extraction_chars as usize);
        let hash = hash_content(&clipped);

        let (source_id, changed) = self
            .repository
            .upsert_source(source_type, source_ref, &hash, project_id)
            .await?;

        if !changed {
            stats.skipped = 1;
            return Ok(stats);
        }

        if let Some(jev) = &self.jev {
            match jev.has_durable_fact(&clipped).await {
                Ok(false) => {
                    stats.skipped = 1;
                    return Ok(stats);
                }
                Ok(true) => {}
                Err(err) => {
                    tracing::warn!(
                        source_type,
                        source_ref,
                        "Jev durable-fact check failed: {err}"
                    );
                }
            }
        }

        let triples = extract_triples(
            &self.provider,
            self.chat_hook.as_ref(),
            &clipped,
            self.config.max_extraction_chars as usize,
        )
        .await;
        match triples {
            Ok(triples) if triples.is_empty() => {
                stats.skipped = 1;
            }
            Ok(triples) => {
                let _ = self.repository.upsert_triples(&source_id, &triples).await?;
                stats.ingested = 1;
            }
            Err(err) => {
                tracing::warn!(
                    source_type,
                    source_ref,
                    "knowledge graph extraction failed: {err}"
                );
                stats.failed = 1;
            }
        }

        Ok(stats)
    }

    pub async fn facts(
        &self,
        query: &str,
        scope: &FactScope,
        limit: usize,
    ) -> Result<Vec<GraphFact>> {
        self.repository.query_facts(query, scope, limit).await
    }

    pub async fn delete_fact(&self, id: &str) -> Result<bool> {
        self.repository.delete_fact(id).await
    }

    pub async fn facts_for_prompt(
        &self,
        query: &str,
        scope: &FactScope,
        max_facts: usize,
    ) -> Result<Vec<String>> {
        if !self.config.enabled || !self.config.auto_context {
            return Ok(Vec::new());
        }

        if max_facts == 0 {
            return Ok(Vec::new());
        }

        let facts = if let Some(jev) = &self.jev {
            let candidates = self
                .repository
                .jev_candidate_facts(query, scope, 64)
                .await?;
            if candidates.is_empty() {
                return Ok(Vec::new());
            }

            let candidate_texts: Vec<_> = candidates.iter().map(fact_for_ranking).collect();
            match jev.rank(query, &candidate_texts).await {
                Ok(scores) if scores.len() == candidates.len() => {
                    let mut ranked: Vec<_> = scores
                        .into_iter()
                        .enumerate()
                        .filter(|(_, score)| score.is_finite() && *score >= 0.5)
                        .map(|(index, score)| (score, index))
                        .collect();
                    ranked.sort_by(|left, right| right.0.total_cmp(&left.0));
                    ranked
                        .into_iter()
                        .take(max_facts)
                        .map(|(_, index)| candidates[index].clone())
                        .collect()
                }
                Ok(scores) => {
                    tracing::warn!(
                        expected = candidates.len(),
                        actual = scores.len(),
                        "Jev fact ranking returned an unexpected number of scores; using lexical fact search"
                    );
                    self.facts(query, scope, max_facts).await?
                }
                Err(err) => {
                    tracing::warn!("Jev fact ranking failed; using lexical fact search: {err}");
                    self.facts(query, scope, max_facts).await?
                }
            }
        } else {
            self.facts(query, scope, max_facts).await?
        };

        Ok(facts.iter().map(format_fact).collect())
    }

    pub async fn facts_as_json(
        &self,
        query: &str,
        scope: &FactScope,
        limit: usize,
    ) -> Result<serde_json::Value> {
        let facts = self.facts(query, scope, limit).await?;
        Ok(json!({ "facts": facts }))
    }
}

fn fact_for_ranking(fact: &GraphFact) -> String {
    format!("{} --{}--> {}", fact.subject, fact.predicate, fact.object)
}

fn format_fact(fact: &GraphFact) -> String {
    if fact.evidence.is_empty() {
        format!(
            "{} --{}--> {} (confidence {:.2}, support {})",
            fact.subject, fact.predicate, fact.object, fact.confidence, fact.support_count
        )
    } else {
        format!(
            "{} --{}--> {} (confidence {:.2}, support {}, evidence: {})",
            fact.subject,
            fact.predicate,
            fact.object,
            fact.confidence,
            fact.support_count,
            fact.evidence[0]
        )
    }
}

fn hash_content(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

fn truncate_text(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_owned();
    }
    input.chars().take(max_chars).collect::<String>()
}
