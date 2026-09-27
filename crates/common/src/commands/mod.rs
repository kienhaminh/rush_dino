//! Versioned command contracts and the envelope shared by every adapter.
mod contract;
mod envelope;

pub use contract::{
    canonical_json, kebab, Audience, Catalog, CommandContract, Declared, Effect, ErrorDoc, Example,
    Neighbor, ResourceSelector, RoutingExample, ScopeIndex,
};
pub use envelope::{
    CommandError, CommandRequest, CommandResult, CommandStatus, ErrorCode, Recovery,
    PROTOCOL_VERSION,
};
