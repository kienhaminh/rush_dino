//! Agent integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

mod conversation_storage;
mod danger_jev;
mod herd_generation;
mod image_backends;
mod inbox_loop;
mod jev_calibration;
mod jev_tool_selection;
mod loop_stall_wrap_up;
mod team_management;
mod tool_call_metrics;
mod tool_discovery;
