//! Server integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/pilot_coding.rs"]
mod coding;
#[path = "../support/pilot_work.rs"]
mod fixture;
#[path = "../support/pilot_planning.rs"]
mod planning;
#[path = "../support/pilot_probes.rs"]
mod probes;
#[path = "../support/mod.rs"]
mod support;

mod agent_team;
mod compaction_e2e;
mod mobile_channel_http;
mod orchestration_profiles;
mod pilot_activation;
mod pilot_cancel;
mod pilot_cancel_restart;
mod pilot_coding;
mod pilot_planning;
mod pilot_planning_restart;
mod pilot_probe_context;
mod pilot_probe_restart;
mod pilot_probes;
mod pilot_recovery;
mod pilot_work;
mod pilot_work_restart;
mod provider_routes;
mod system_smoke;
mod ws_chat_overrides;
