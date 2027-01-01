//! Plugin management and progressive-disclosure skill discovery (data-driven, zero traits).
mod builtin;
mod manager;
mod manifest;
mod skills;
mod types;

pub use manager::PluginManager;
pub use skills::format_skills_block;
pub use types::{NewSkill, PluginContext, PluginRecord, SkillRecord, ToolRegistrar};
