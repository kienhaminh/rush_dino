//! What the `rushdino` CLI runs on an agent's behalf: recall, Knowledge search and the inbox.
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, AppError, Result};
use serde_json::{json, Value};

use crate::{
    caller::Caller,
    engine::AgentEngine,
    library::Library,
    observations::ObservationStore,
    project_scope::{self, ProjectScope},
    recall::{history::HistoryRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tools::bash::with_tool_execution_context,
};

/// How Knowledge layers and kinds relate; returned with every Knowledge search.
pub const KNOWLEDGE_PRECEDENCE: &str = "Documents are sources of truth; facts are derived from \
    conversations and documents and may be stale or wrong, so a document wins over a fact. \
    Project knowledge applies only to its Project; never carry it into another.";

impl AgentEngine {
    /// Runs one CLI kind as `caller`, the agent whose shell ran the command, or as trusted Main
    /// in the desktop conversation when an operator ran it. A caller's own Project binds the
    /// scope; `project` applies only to a caller outside one. Each kind runs its plain recall,
    /// search or inbox function, no tool, and its output is returned as produced.
    pub async fn run_agent_tool(
        &self,
        kind: &str,
        args: Value,
        project: Option<String>,
        caller: Option<Caller>,
    ) -> Result<String> {
        if !matches!(kind, "history" | "memory" | "knowledge" | "inbox") {
            return Err(AppError::Validation(format!(
                "kind must be history, memory, knowledge or inbox, not {kind}"
            )));
        }
        let caller = caller.unwrap_or_else(|| Caller {
            actor: "main".to_owned(),
            conversation: Some(DESKTOP_CONVERSATION_ID.to_owned()),
            ..Caller::default()
        });
        let scope = match (&caller.project, project) {
            // An agent cannot read another Project's layer by naming it.
            (Some(own), Some(other)) if *own != other => {
                return Err(AppError::Validation(format!(
                    "this agent works in Project {own}; it cannot read Project {other}"
                )))
            }
            (Some(_), _) => caller.scope(),
            (None, project) => project.map_or(ProjectScope::Main, ProjectScope::Project),
        };
        let run = async {
            match kind {
                "history" => HistoryRecall::new(self.pool.clone()).run(args).await,
                "memory" => {
                    MemoryRecall::new(
                        self.memory.clone(),
                        ObservationStore::new(self.pool.clone()),
                        self.jev.clone(),
                    )
                    .run(args)
                    .await
                }
                "inbox" => {
                    TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                        .run(args)
                        .await
                }
                _ => self.knowledge_search(&args).await,
            }
        };
        with_tool_execution_context(caller.context(), project_scope::within(Some(scope), run)).await
    }

    /// Knowledge in labelled layers (ADR 0052): Documents (a Project's files, sources of truth)
    /// and facts (derived by the knowledge graph). Inside a Project: its `project` layer and the
    /// `global` facts; outside: every Project that matches under `projects`, and `global`.
    /// Documents always belong to a Project, so the global layer holds facts only.
    pub(crate) async fn knowledge_search(&self, args: &Value) -> Result<String> {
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
            self.memory.root().clone(),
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
        let Some(graph) = &self.knowledge_graph else {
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
