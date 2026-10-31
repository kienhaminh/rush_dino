//! Memory search in labelled layers: the running Project's Memory (or, outside any Project,
//! every Project's, each in its own layer) and the workspace's global Memory (ADR 0048, 0049). Each layer carries the Memory records dreams distilled and the
//! Observations they have not consolidated yet; the global layer also carries matching excerpts
//! of the memory files. Keeping the layers apart stops one Project's facts being read as the
//! user's general preferences, or as another Project's.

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

/// How the layers relate; returned with every search that has a Project layer.
pub const PRECEDENCE: &str = "Project Memory is about this Project only; for its work it wins \
    where it conflicts with global Memory. Global Memory is about the user across all work. \
    Never apply one Project's Memory to another.";

/// How the layers relate when a search outside any Project returns several Projects.
pub const PRECEDENCE_ACROSS: &str =
    "Each entry under `projects` is about that Project only: use it \
    for that Project's work and never apply it to another Project or to the user in general. \
    Global Memory is about the user across all work.";

pub struct MemorySearchTool {
    memory: Arc<MemoryManager>,
    observations: ObservationStore,
    jev: Option<Arc<JevClient>>,
}

/// Which layers a search reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layers {
    All,
    Project,
    Global,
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

    /// Unconsolidated Observations of one scope (`None` is global) that share a query term.
    async fn observations(
        &self,
        project_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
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

    /// Active Memory records of one dream scope (`global` or a Project id).
    async fn records(&self, scope: &str, query: &str, limit: usize) -> Result<Vec<Value>> {
        Ok(
            crate::dreaming::records::search_memory(self.observations.pool(), scope, query, limit)
                .await?
                .into_iter()
                .map(|record| {
                    json!({
                        "id": record.id,
                        "text": record.text,
                        "subject": record.subject,
                        "attribute": record.attribute,
                        "tier": record.tier,
                        "updatedAt": record.updated_at
                    })
                })
                .collect(),
        )
    }

    /// A layer part that must not hide the rest when its store cannot be read.
    fn or_empty(part: &str, result: Result<Vec<Value>>) -> Vec<Value> {
        result.unwrap_or_else(|error| {
            tracing::warn!(%error, part, "memory_search could not read a layer part");
            Vec::new()
        })
    }

    /// One Project's layer: its Memory records and Observations, with its id and name.
    async fn project_layer(&self, project_id: &str, query: &str, max_results: usize) -> Value {
        json!({
            "projectId": project_id,
            "name": self.project_name(project_id).await,
            "memory": Self::or_empty("project memory", self.records(project_id, query, max_results).await),
            "observations": Self::or_empty(
                "project observations",
                self.observations(Some(project_id), query, max_results).await,
            ),
        })
    }

    /// Whether only the operator reads this run's answer: the chat it serves is not a Telegram
    /// conversation, or is a linked private Telegram chat.
    async fn operator_reads(&self) -> bool {
        // A delegate or inbox run answers for the chat it serves.
        let Some(conversation) =
            crate::tools::bash::current_tool_execution_context().and_then(|context| {
                context
                    .root_chat
                    .map(|root| root.conversation_id)
                    .or_else(|| {
                        crate::agent_message_store::origin_of_conversation(
                            context.conversation_id.as_deref(),
                        )
                        .map(str::to_owned)
                    })
            })
        else {
            return true;
        };
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT 1 FROM conversations WHERE id=?1 AND source='telegram') \
             OR (EXISTS(SELECT 1 FROM telegram_chat_bindings WHERE conversation_id=?1) \
                 AND NOT EXISTS(SELECT 1 FROM telegram_group_bindings WHERE conversation_id=?1))",
        )
        .bind(&conversation)
        .fetch_one(self.observations.pool().as_ref())
        .await
        .unwrap_or(false)
    }

    async fn project_ids(&self) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM projects ORDER BY name, id")
                .fetch_all(self.observations.pool().as_ref())
                .await?,
        )
    }

    async fn project_name(&self, project_id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
            .bind(project_id)
            .fetch_optional(self.observations.pool().as_ref())
            .await
            .ok()
            .flatten()
    }

    /// Excerpts of the global memory files that match `query`.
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
        "Search memory before answering questions about prior work, decisions, preferences, or \
         todos. Results come in labelled layers: `project` (this Project's Memory, inside a \
         Project) or `projects` (each Project's Memory, outside any Project), and `global` (the \
         user's Memory across all work, with matching memory-file excerpts). Each layer has distilled Memory records and Observations not yet consolidated. \
         For Project work, Project Memory wins where the layers conflict; never carry one \
         Project's Memory into another."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search terms to look for in memory."
                },
                "layer": {
                    "type": "string",
                    "enum": ["all", "project", "global"],
                    "description": "Which layers to search (default all). Outside a Project, `project` searches every Project."
                },
                "maxResults": {
                    "type": "number",
                    "description": "Maximum results per part of a layer (default 10).",
                    "minimum": 1
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        crate::audience::guard("memory_search")?;
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
        let layers = match args.get("layer").and_then(Value::as_str).unwrap_or("all") {
            "all" => Layers::All,
            "project" => Layers::Project,
            "global" => Layers::Global,
            other => {
                return Err(AppError::Validation(format!(
                    "layer must be all, project or global, not {other}"
                )))
            }
        };
        let max_results = args
            .get("maxResults")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_MAX_RESULTS)
            .clamp(1, 50);
        let scope = project_scope::current();
        let project_id = scope.as_ref().and_then(|scope| scope.project_id());

        let mut result = json!({"query": query});
        if layers != Layers::Global {
            match project_id {
                Some(project_id) => {
                    result["project"] = self.project_layer(project_id, query, max_results).await;
                    result["precedence"] = json!(PRECEDENCE);
                }
                // Outside any Project the harness finds every Project's Memory, each in its own
                // labelled layer, as history and Library search do (ADR 0049).
                // A conversation other people read (a shared Telegram group, an unlinked chat)
                // gets no Project Memory.
                None if !self.operator_reads().await => {}
                None => {
                    let mut projects = Vec::new();
                    let ids = self.project_ids().await.unwrap_or_else(|error| {
                        tracing::warn!(%error, "memory_search could not list Projects");
                        Vec::new()
                    });
                    for id in ids {
                        let layer = self.project_layer(&id, query, max_results).await;
                        let empty = |key: &str| layer[key].as_array().is_none_or(Vec::is_empty);
                        if !empty("memory") || !empty("observations") {
                            projects.push(layer);
                        }
                    }
                    result["projects"] = json!(projects);
                    result["precedence"] = json!(PRECEDENCE_ACROSS);
                }
            }
        }
        if layers != Layers::Project {
            result["global"] = json!({
                "memory": Self::or_empty("global memory", self.records("global", query, max_results).await),
                "files": self.file_hits(query, max_results).await,
                "observations": Self::or_empty(
                    "global observations",
                    self.observations(None, query, max_results).await,
                ),
            });
        }
        serde_json::to_string_pretty(&result).map_err(|e| AppError::Agent(e.to_string()))
    }
}

#[cfg(test)]
#[path = "memory_search_tests.rs"]
mod tests;
