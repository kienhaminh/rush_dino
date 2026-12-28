//! Scheduled, provider-free maintenance of existing memory. No transcript extraction.
use rushdino_workspace_hack as _;

pub mod impact;
pub mod records;
pub mod runs;
pub mod schedule;
pub mod signals;
pub use runs::{DreamRun, DreamStatus};
pub use rushdino_agent::tracing::dream_telemetry as telemetry;

use rushdino_common::{config::DreamingConfig, Result};
use sqlx::SqlitePool;
use std::sync::Arc;

#[derive(Clone)]
pub struct Dreamer {
    pool: Arc<SqlitePool>,
}

impl Dreamer {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }

    /// The unique running row excludes concurrent dreams. Every edit commits with its journal.
    pub async fn run(&self, settings: DreamingConfig) -> Result<DreamRun> {
        let run = runs::begin(&self.pool).await?;
        let (status, detail) = match self.maintain(&run.id, settings.max_operations).await {
            Ok(0) => (
                DreamStatus::Skipped,
                Some("No memory cleanup needed".to_owned()),
            ),
            Ok(_) => (DreamStatus::Completed, None),
            Err(error) => (DreamStatus::Failed, Some(error.to_string())),
        };
        runs::finish(&self.pool, &run.id, status, detail.as_deref()).await?;
        runs::get(&self.pool, &run.id).await
    }

    async fn maintain(&self, id: &str, limit: usize) -> Result<usize> {
        if limit == 0 {
            return Ok(0);
        }
        let count = records::tidy(&self.pool, id, limit).await?;
        let graph = rushdino_context::maintain_context_graph(&self.pool, 5, 0.05).await?;
        Ok(count
            + graph.anchors_flagged_noisy
            + graph.supersedes_edges_added
            + graph.contradicts_edges_added)
    }
}
