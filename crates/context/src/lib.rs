//! Mini Knowledge Graph and Context Map builder for bot wake-up reasoning.

pub mod backfill;
#[cfg(test)]
mod eval;
pub mod extractor;
pub mod map_builder;
pub mod query;
pub mod store;
pub mod telemetry;
pub mod types;
pub mod visibility;

pub use backfill::{backfill_all, BackfillReport};
pub use extractor::{AnchorExtractor, AnchorKind, DictionaryTerms, ExtractedAnchor};
pub use map_builder::{
    build_context_map, build_context_map_from_graph, estimate_tokens, InMemoryGraph,
};
pub use query::{
    expand_node, inspect_nodes, search_context_map, ExpandMode, ExpandResult, FindResult,
    InspectResult, InspectedNode,
};
pub use store::{
    delete_node_in, ensure_stub_node_in, get_snapshot, link_wake_origin_in, prune_map_history,
    recompute_degrees, record_telemetry, save_snapshot, sync_agent_message_in, sync_bot_by_id_in,
    sync_bot_in, sync_bot_task_in, sync_derived_record_by_id_in, sync_derived_record_in,
    sync_document_review_in, sync_group_message_in, sync_handoff_revision_in, sync_observation_in,
    sync_task_evidence_in, sync_task_note_in, sync_task_wait_in, upsert_edge_in, upsert_node_in,
    AgentMessageGraphRecord, BotGraphRecord, DerivedRecordGraphRecord, DocumentReviewGraphRecord,
    GroupMessageGraphRecord, HandoffGraphRecord, ObservationGraphRecord, TaskGraphRecord,
    TaskNoteGraphRecord, TaskWaitGraphRecord, DEFAULT_HUB_DEGREE_CAP,
};
pub use telemetry::{
    analyze_anchor_noise, maintain_context_graph, record_map_access_telemetry, AnchorNoiseReport,
    MaintenanceReport, MapAccessOutcome,
};
pub use types::*;
