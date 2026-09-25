//! CLI integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

#[path = "../support/orchestration_http.rs"]
mod http;
#[path = "../support/orchestration_server.rs"]
mod server_fixture;
#[path = "../../../server/tests/support/mod.rs"]
mod support;

mod orchestration;
mod orchestration_artifact;
mod orchestration_connections;
mod orchestration_work;
mod orchestration_work_reads;
mod orchestration_work_real;
