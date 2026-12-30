//! CLI integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/mod.rs"]
mod support;

mod automatic_updates;
mod background_processes;
mod cli_routes;
mod devices_cli;
mod domain_cli;
mod headless_setup;
mod invalid_config;
mod operator_auth_cli;
mod pair_cli;
mod parent_lifeline;
mod rest_cli;
mod session_cli;
