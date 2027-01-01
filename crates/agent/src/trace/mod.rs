//! Bot execution tracing, token usage, and prompt-cache telemetry backed by SQLite.
mod scope;
mod store;
mod types;

pub use scope::{TraceScope, TracedModel, TracedTools};
pub use store::TraceStore;
pub use types::{
    BotMetrics, KindMetrics, MetricsQuery, ModelMetrics, TraceDetail, TraceList, TraceMetrics,
    TraceQuery, TraceSpan, TraceSummary,
};
