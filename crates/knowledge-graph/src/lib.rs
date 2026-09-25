//! Local SQLite knowledge graph: LLM-extracted facts with source evidence.
mod extractor;
mod models;
mod repository;
mod service;

pub use models::{ExtractedTriple, GraphFact, IngestStats};
pub use service::{is_supported_text_file, KnowledgeGraphService};
