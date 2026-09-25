//! Server integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod agent_team;
mod compaction_e2e;
mod provider_routes;
mod system_smoke;
mod ws_chat_overrides;
