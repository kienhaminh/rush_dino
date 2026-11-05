//! Versioned command contracts and the envelope shared by every adapter.
mod contract;
mod cli;
pub use cli::{cli_request, split_cli_words};
mod envelope;

pub use contract::{
    Audience, Catalog, CommandContract, Declared, Effect, ErrorDoc, Example, Neighbor,
    ResourceSelector, RoutingExample, ScopeIndex, canonical_json, kebab,
};
pub use envelope::{
    CommandError, CommandRequest, CommandResult, CommandStatus, ErrorCode, PROTOCOL_VERSION,
    Recovery,
};
