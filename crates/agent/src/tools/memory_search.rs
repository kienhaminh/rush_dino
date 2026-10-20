//! Memory search tool — full-text search across memory markdown files.
//! Ported from OpenClaw's memory_search tool (simplified; uses substring matching
//! since we don't have an embedding backend here).

use std::sync::Arc;
use std::{fs, path::PathBuf};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{jev::JevClient, AppError, Result};

use crate::memory::MemoryManager;
use crate::observations::ObservationStore;
use crate::project_scope;
use crate::tool_registry::Tool;

const DEFAULT_MAX_RESULTS: usize = 10;
const SNIPPET_CONTEXT_LINES: usize = 2;

pub struct MemorySearchTool {
    memory: Arc<MemoryManager>,
    observations: ObservationStore,
    jev: Option<Arc<JevClient>>,
}

impl MemorySearchTool {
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

    /// Unconsolidated Observations of the running turn's scope that share a query term.
    async fn observations(&self, query: &str, limit: usize) -> Result<Vec<Value>> {
        let scope = project_scope::current();
        let project_id = scope.as_ref().and_then(|scope| scope.project_id());
        Ok(self
            .observations
            .search_unconsolidated(project_id, query, limit)
            .await?
            .into_iter()
            .map(|observation| {
                json!({
                    "id": observation.id,
                    "content": observation.content,
                    "provenance": observation.provenance,
                    "kind": observation.kind,
                    "createdAt": observation.created_at,
                    "unconsolidated": true
                })
            })
            .collect())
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

#[async_trait]
impl Tool for MemorySearchTool {
    fn name(&self) -> &str {
        "memory_search"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Search memory before answering questions about prior work, decisions, preferences, or todos. Returns matching excerpts of MEMORY.md and memory/daily/*.md with file path and line number, and matching Observations that Dreaming extracted from earlier conversations."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search terms to look for in memory files."
                },
                "maxResults": {
                    "type": "number",
                    "description": "Maximum results to return (default 10).",
                    "minimum": 1
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        if crate::tools::bash::current_tool_execution_context()
            .is_some_and(|context| context.actor_id != "main" || context.delegation_depth > 0)
        {
            return Err(AppError::Validation(
                "team agents do not read Memory directly; ask Main with ask_main".to_owned(),
            ));
        }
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
        // Observations add to the file results; failing to read them must not hide those.
        let observations = self
            .observations(query, max_results)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "memory_search could not read Observations");
                Vec::new()
            });

        if let Some(jev) = &self.jev {
            match self.memory.select_relevant(jev, query, max_results).await {
                Ok(snippets) => {
                    let results: Vec<Value> = snippets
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
                    return serde_json::to_string_pretty(&json!({
                        "query": query,
                        "count": results.len(),
                        "results": results,
                        "observations": observations
                    }))
                    .map_err(|err| AppError::Agent(err.to_string()));
                }
                Err(err) => tracing::warn!("Jev memory search failed: {err}"),
            }
        }

        let query_lower = query.to_lowercase();
        let root = self.memory.root().clone();
        let memory_dir = root.join("memory");

        // Collect memory files: root-level identity files + canonical MEMORY.md + daily memory dir.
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
            // Use relative path for display
            let display = file_path
                .strip_prefix(&root)
                .unwrap_or(file_path)
                .display()
                .to_string();
            let hits = search_file(&content, &query_lower, &display, SNIPPET_CONTEXT_LINES);
            all_hits.extend(hits);
        }

        // Sort by score descending, then file path + line
        all_hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        all_hits.truncate(max_results);

        let results: Vec<Value> = all_hits
            .into_iter()
            .map(|h| {
                json!({
                    "path": h.path,
                    "line": h.line,
                    "score": h.score,
                    "snippet": h.snippet
                })
            })
            .collect();

        let result = json!({
            "query": query,
            "count": results.len(),
            "results": results,
            "observations": observations
        });

        serde_json::to_string_pretty(&result).map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
#[path = "memory_search_tests.rs"]
mod tests;
