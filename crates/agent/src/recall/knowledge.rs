//! Knowledge search in labelled layers (ADR 0052): Documents (a Project's files, sources of
//! truth) and facts derived by the knowledge graph.
use std::{path::PathBuf, sync::Arc};

use rushdino_common::{jev::JevClient, AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::{
    knowledge_graph::KnowledgeGraphAccess,
    library::Library,
    project_scope::{self, ProjectScope},
};

/// How Knowledge layers and kinds relate; returned with every Knowledge search.
pub const KNOWLEDGE_PRECEDENCE: &str = "Documents are sources of truth; facts are derived from \
    conversations and documents and may be stale or wrong, so a document wins over a fact. \
    Project knowledge applies only to its Project; never carry it into another.";

/// What a Knowledge search reads.
pub struct KnowledgeRecall {
    pub pool: Arc<SqlitePool>,
    pub memory_root: PathBuf,
    pub jev: Option<Arc<JevClient>>,
    pub graph: Option<Arc<dyn KnowledgeGraphAccess>>,
}

impl KnowledgeRecall {
    /// Knowledge in labelled layers (ADR 0052): Documents (a Project's files, sources of truth)
    /// and facts (derived by the knowledge graph). Inside a Project: its `project` layer and the
    /// `global` facts; outside: every Project that matches under `projects`, and `global`.
    /// Documents always belong to a Project, so the global layer holds facts only.
    pub async fn run(&self, args: &Value) -> Result<String> {
        crate::audience::guard("knowledge search")?;
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(10, |n| n.clamp(1, 50) as usize);
        let library = Library::new(
            (*self.pool).clone(),
            self.memory_root.clone(),
            self.jev.clone(),
        );
        let scope = project_scope::current().unwrap_or(ProjectScope::Main);
        let documents = library.search(&scope, query, limit).await?;
        let global_facts = self.facts(query, &ProjectScope::Main, limit, true).await;
        let global_ids: Vec<Value> = global_facts.iter().map(|fact| fact["id"].clone()).collect();

        let projects: Vec<String> = match &scope {
            ProjectScope::Project(id) => vec![id.clone()],
            ProjectScope::Main => {
                sqlx::query_scalar("SELECT id FROM projects ORDER BY name, id")
                    .fetch_all(self.pool.as_ref())
                    .await?
            }
        };
        let mut layers = Vec::new();
        for id in &projects {
            let project_documents: Vec<&crate::library::Hit> = documents
                .iter()
                .filter(|hit| &hit.project_id == id)
                .collect();
            // A Project sees its own and global facts; its layer keeps only its own.
            let facts: Vec<Value> = self
                .facts(query, &ProjectScope::Project(id.clone()), limit, false)
                .await
                .into_iter()
                .filter(|fact| !global_ids.contains(&fact["id"]))
                .collect();
            if project_documents.is_empty() && facts.is_empty() && projects.len() > 1 {
                continue;
            }
            layers.push(json!({
                "projectId": id,
                "name": library.project_name(id).await?,
                "documents": project_documents,
                "facts": facts,
            }));
        }
        let mut result = json!({
            "query": query,
            "global": {"documents": [], "facts": global_facts},
            "precedence": KNOWLEDGE_PRECEDENCE,
        });
        match scope {
            ProjectScope::Project(_) => result["project"] = layers.pop().unwrap_or(Value::Null),
            ProjectScope::Main => result["projects"] = json!(layers),
        }
        Ok(result.to_string())
    }

    /// Knowledge-graph facts visible from `scope`; `global_only` asks for global facts alone.
    async fn facts(
        &self,
        query: &str,
        scope: &ProjectScope,
        limit: usize,
        global_only: bool,
    ) -> Vec<Value> {
        let Some(graph) = &self.graph else {
            return Vec::new();
        };
        // `None` is the graph's global-only scope.
        let scope = (!global_only).then_some(scope);
        match graph.facts_as_json(query, scope, limit).await {
            Ok(value) => value["facts"].as_array().cloned().unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "knowledge search could not read facts");
                Vec::new()
            }
        }
    }
}
