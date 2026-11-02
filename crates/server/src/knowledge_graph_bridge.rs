use std::sync::Arc;

use async_trait::async_trait;

use rushdino_agent::{project_scope::ProjectScope, KnowledgeGraphAccess};
use rushdino_common::Result;
use rushdino_knowledge_graph::{FactScope, KnowledgeGraphService};

/// Adapts [`KnowledgeGraphService`] to the [`KnowledgeGraphAccess`] trait expected by the
/// agent engine. The bridge lives in the server crate because it depends on
/// both `rushdino-agent` and `rushdino-knowledge-graph`.
pub struct KnowledgeGraphBridge {
    service: Arc<KnowledgeGraphService>,
}

impl KnowledgeGraphBridge {
    pub fn new(service: Arc<KnowledgeGraphService>) -> Self {
        Self { service }
    }
}

fn fact_scope(scope: Option<&ProjectScope>) -> FactScope {
    match scope {
        Some(ProjectScope::Main) => FactScope::All,
        Some(ProjectScope::Project(id)) => FactScope::Project(id.clone()),
        None => FactScope::Global,
    }
}

#[async_trait]
impl KnowledgeGraphAccess for KnowledgeGraphBridge {
    async fn ingest_text(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        scope: Option<&ProjectScope>,
    ) -> Result<()> {
        let project = scope.and_then(ProjectScope::project_id);
        let _ = self
            .service
            .ingest_text(source_type, source_ref, text, project)
            .await?;
        Ok(())
    }

    async fn ingest_text_retryable(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        scope: Option<&ProjectScope>,
    ) -> Result<()> {
        let project = scope.and_then(ProjectScope::project_id);
        let stats = self
            .service
            .ingest_text(source_type, source_ref, text, project)
            .await?;
        if stats.failed > 0 {
            return Err(rushdino_common::AppError::Agent(
                "knowledge graph extraction failed".into(),
            ));
        }
        Ok(())
    }

    async fn facts_for_prompt(
        &self,
        query: &str,
        scope: Option<&ProjectScope>,
        max_facts: usize,
    ) -> Result<Vec<String>> {
        let configured = self.service.config().max_context_facts as usize;
        let limit = max_facts.min(configured).max(1);
        self.service
            .facts_for_prompt(query, &fact_scope(scope), limit)
            .await
    }

    async fn facts_as_json(
        &self,
        query: &str,
        scope: Option<&ProjectScope>,
        limit: usize,
    ) -> Result<serde_json::Value> {
        self.service
            .facts_as_json(query, &fact_scope(scope), limit)
            .await
    }
}
