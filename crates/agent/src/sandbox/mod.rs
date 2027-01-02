//! 3-Zone Machine-Wide Sandbox engine: policy, env scrubbing, egress proxy, OS confinement,
//! git checkpoints, and SQLite persistence.

mod checkpoint;
mod engine;
mod env;
mod os;
mod policy;
mod proxy;
mod store;
mod zones;

pub use checkpoint::{CheckpointManager, RestoreResult};
pub use engine::{Sandbox, SandboxConfig, ShellOutcome, TurnSandbox, TurnSandboxRequest};
pub use env::scrub_env;
pub use policy::{AccessDecision, SandboxPolicy, Zone};
pub use proxy::{EgressProxy, ProxyScope, TurnProxy};
pub use store::{
    GrantKind, GrantSource, NewGrant, NewPending, PendingDecision, PendingStatus, ResolvedPending,
    SandboxCheckpoint, SandboxGrant, SandboxPending, SandboxStore,
};
pub use zones::{canonicalize_path, extract_operator_hosts, extract_operator_paths};
