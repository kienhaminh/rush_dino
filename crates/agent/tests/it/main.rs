//! Agent integration tests, linked into one binary so the workspace builds a
//! single test executable instead of one per file.

mod conversation_storage;
mod danger_jev;
mod image_backends;
mod inbox_loop;
mod jev_calibration;
mod loop_stall;
mod output_limit;
mod tool_call_metrics;
