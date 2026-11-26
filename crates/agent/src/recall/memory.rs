//! Memory search (ADR 0048, 0049): the Memory records dreams distilled, the Observations they
//! have not consolidated yet, and matching excerpts of the memory files, all install-wide.

use std::sync::Arc;
use std::{fs, path::PathBuf};

use serde_json::{json, Value};

use rushdino_common::{jev::JevClient, AppError, Result};

use crate::memory::MemoryManager;
use crate::observations::ObservationStore;

const DEFAULT_MAX_RESULTS: usize = 10;
const SNIPPET_CONTEXT_LINES: usize = 2;

pub struct MemoryRecall {
    memory: Arc<MemoryManager>,
    observations: ObservationStore,
    jev: Option<Arc<JevClient>>,
}

impl MemoryRecall {
    pub fn new(
        memory: Arc<MemoryManager>,
        observations: ObservationStore,
        jev: Option<Arc<JevClient>>,
    ) -> Self {
        Self {
            memory,
            observations,
            jev,
        }
    }

    /// Unconsolidated Observations that share a query term.
    async fn observations(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        Ok(self
            .observations
            .search_unconsolidated(query, limit)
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

    /// Active Memory records.
    async fn records(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        Ok(
            crate::dreaming::records::search_memory(self.observations.pool(), query, limit)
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

    /// Excerpts of the memory files that match `query`.
    async fn file_hits(&self, query: &str, max_results: usize) -> Vec<Value> {
        if let Some(jev) = &self.jev {
            match self.memory.select_relevant(jev, query, max_results).await {
                Ok(snippets) => {
                    return snippets
                        .into_iter()
                        .map(|snippet| {
                            json!({
                                "path": snippet.path,
                                "line": snippet.line,
                                "score": snippet.relevance,
                                "snippet": snippet.content
                            })
                        })
                        .collect();
                }
                Err(err) => tracing::warn!("Jev memory search failed: {err}"),
            }
        }

        let query_lower = query.to_lowercase();
        let root = self.memory.root().clone();
        let memory_dir = root.join("memory");

        // Root-level identity files, the canonical MEMORY.md, then the memory directory.
        let mut all_files: Vec<PathBuf> = Vec::new();
        for name in &["SOUL.md", "USER.md", "AGENTS.md", "IDENTITY.md", "TOOLS.md"] {
            let path = root.join(name);
            if path.exists() {
                all_files.push(path);
            }
        }
        let root_memory = root.join("MEMORY.md");
        if root_memory.exists() {
            all_files.push(root_memory);
        }
        let mut nested = collect_md_files(&memory_dir);
        nested.retain(|path| path.file_name().and_then(|name| name.to_str()) != Some("MEMORY.md"));
        all_files.append(&mut nested);

        let mut all_hits: Vec<SearchHit> = Vec::new();
        for file_path in &all_files {
            let Ok(content) = fs::read_to_string(file_path) else {
                continue;
            };
            let display = file_path
                .strip_prefix(&root)
                .unwrap_or(file_path)
                .display()
                .to_string();
            all_hits.extend(search_file(
                &content,
                &query_lower,
                &display,
                SNIPPET_CONTEXT_LINES,
            ));
        }
        all_hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        all_hits.truncate(max_results);
        all_hits
            .into_iter()
            .map(|h| {
                json!({
                    "path": h.path,
                    "line": h.line,
                    "score": h.score,
                    "snippet": h.snippet
                })
            })
            .collect()
    }
}

/// Walk a directory and collect all `.md` file paths.
fn collect_md_files(dir: &PathBuf) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return files;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("agents")
                && dir.file_name().and_then(|n| n.to_str()) == Some("memory")
            {
                continue;
            }
            let mut nested = collect_md_files(&path);
            files.append(&mut nested);
        } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
            files.push(path);
        }
    }
    files
}

#[derive(Debug)]
struct SearchHit {
    path: String,
    line: usize,
    snippet: String,
    score: usize,
}

/// Search `content` for `query` (case-insensitive), returning line-level hits.
fn search_file(content: &str, query_lower: &str, path: &str, context: usize) -> Vec<SearchHit> {
    let lines: Vec<&str> = content.lines().collect();
    let mut hits = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let line_lower = line.to_lowercase();
        if !line_lower.contains(query_lower) {
            continue;
        }
        // Count occurrences as score
        let score = line_lower.matches(query_lower).count();
        let start = idx.saturating_sub(context);
        let end = (idx + context + 1).min(lines.len());
        let snippet = lines[start..end].join("\n");
        hits.push(SearchHit {
            path: path.to_owned(),
            line: idx + 1,
            snippet,
            score,
        });
    }
    hits
}

impl MemoryRecall {
    /// Searches Memory.
    pub async fn run(&self, args: Value) -> Result<String> {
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
        let result = json!({
            "query": query,
            "memory": Self::or_empty("memory", self.records(query, max_results).await),
            "files": self.file_hits(query, max_results).await,
            "observations": Self::or_empty(
                "observations",
                self.observations(query, max_results).await,
            ),
        });
        serde_json::to_string_pretty(&result).map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
