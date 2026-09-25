use std::{path::Path, sync::Arc};

use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use rushdino_common::{config::KnowledgeGraphConfig, Result};
use rushdino_providers::Provider;

use crate::{
    extractor::extract_triples,
    models::{GraphFact, IngestStats},
    repository::KnowledgeGraphRepository,
};

#[derive(Clone)]
pub struct KnowledgeGraphService {
    repository: Arc<KnowledgeGraphRepository>,
    provider: Arc<Provider>,
    config: KnowledgeGraphConfig,
}

impl KnowledgeGraphService {
    pub fn new(pool: SqlitePool, provider: Arc<Provider>, config: KnowledgeGraphConfig) -> Self {
        Self {
            repository: Arc::new(KnowledgeGraphRepository::new(pool)),
            provider,
            config,
        }
    }

    pub fn config(&self) -> &KnowledgeGraphConfig {
        &self.config
    }

    pub async fn ingest_text(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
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
            .upsert_source(source_type, source_ref, &hash)
            .await?;

        if !changed {
            stats.skipped = 1;
            return Ok(stats);
        }

        let triples = extract_triples(
            &self.provider,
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

    pub async fn ingest_document_file(&self, path: &Path) -> Result<IngestStats> {
        let text = tokio::fs::read_to_string(path).await?;
        self.ingest_text("document", &path.display().to_string(), &text)
            .await
    }

    pub async fn facts(&self, query: &str, limit: usize) -> Result<Vec<GraphFact>> {
        self.repository.query_facts(query, limit).await
    }

    pub async fn facts_for_prompt(
        &self,
        query: &str,
        _conversation_id: Option<&str>,
        max_facts: usize,
    ) -> Result<Vec<String>> {
        if !self.config.enabled || !self.config.auto_context {
            return Ok(Vec::new());
        }

        let facts = self.facts(query, max_facts).await?;
        Ok(facts
            .into_iter()
            .map(|fact| {
                if fact.evidence.is_empty() {
                    format!(
                        "{} --{}--> {} (confidence {:.2}, support {})",
                        fact.subject,
                        fact.predicate,
                        fact.object,
                        fact.confidence,
                        fact.support_count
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
            })
            .collect())
    }

    pub async fn facts_as_json(&self, query: &str, limit: usize) -> Result<serde_json::Value> {
        let facts = self.facts(query, limit).await?;
        Ok(json!({ "facts": facts }))
    }
}

pub fn is_supported_text_file(path: &Path) -> bool {
    const EXTENSIONS: &[&str] = &[
        "txt", "md", "markdown", "json", "jsonl", "yaml", "yml", "toml", "ini", "log", "rs", "ts",
        "tsx", "js", "jsx", "py", "go", "java", "kt", "swift", "c", "cpp", "h", "hpp", "sh", "zsh",
        "bash", "sql", "html", "css", "scss", "xml", "csv",
    ];

    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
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
