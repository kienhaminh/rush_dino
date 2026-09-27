//! Local SQLite knowledge graph: LLM-extracted facts with source evidence.
mod extractor;
mod models;
mod repository;
mod service;

pub use models::{ExtractedTriple, FactScope, GraphFact, IngestStats};
pub use service::KnowledgeGraphService;

/// Routes extraction calls through the caller's LLM gate (e.g. the spend ledger).
pub type ChatHook = std::sync::Arc<
    dyn Fn(
            std::sync::Arc<rushdino_providers::Provider>,
            rushdino_providers::types::ChatRequest,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = rushdino_common::Result<rushdino_providers::types::ChatResponse>,
                    > + Send,
            >,
        > + Send
        + Sync,
>;
