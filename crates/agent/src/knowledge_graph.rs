use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::Result;

use crate::project_scope::ProjectScope;

/// `scope` tags ingested Knowledge with its Project (Main and unscoped work
/// write global Knowledge) and limits queries: a Project sees its own and
/// global Knowledge, Main sees all, unscoped work sees only global.
#[async_trait]
pub trait KnowledgeGraphAccess: Send + Sync {
    async fn ingest_text(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        scope: Option<&ProjectScope>,
    ) -> Result<()>;

    /// Returns an error when extraction should be retried by a durable caller.
    async fn ingest_text_retryable(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        scope: Option<&ProjectScope>,
    ) -> Result<()> {
        self.ingest_text(source_type, source_ref, text, scope).await
    }

    async fn facts_for_prompt(
        &self,
        query: &str,
        scope: Option<&ProjectScope>,
        max_facts: usize,
    ) -> Result<Vec<String>>;

    async fn facts_as_json(
        &self,
        query: &str,
        scope: Option<&ProjectScope>,
        limit: usize,
    ) -> Result<Value>;
}
