//! Built-in `coding` Space: repositories, work items, runs, read-only Main query tools,
//! Space-owned coding teammates, `coding-workflow` skill, and `/spaces/coding` screen.

use std::sync::Arc;

use rushdino_agent::tool_registry::Tool;
use rushdino_space::{
    Space, SpaceMigration, SpaceReader, SpaceScreenSpec, SpaceSkillSpec, SpaceTeammateSpec,
};

mod migrations;
mod teammates;
mod tools;

#[derive(Debug, Default, Clone, Copy)]
pub struct CodingSpace;

impl CodingSpace {
    pub fn new() -> Self {
        Self
    }
}

impl Space for CodingSpace {
    fn id(&self) -> &'static str {
        "coding"
    }

    fn description(&self) -> &'static str {
        "Repository tracking, coding work items, execution runs, and specialist coding teammates."
    }

    fn migrations(&self) -> &'static [SpaceMigration] {
        &migrations::MIGRATIONS
    }

    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        tools::main_tools(reader)
    }

    fn teammates(&self) -> Vec<SpaceTeammateSpec> {
        teammates::teammates()
    }

    fn skills(&self) -> Vec<SpaceSkillSpec> {
        teammates::skills()
    }

    fn screens(&self) -> Vec<SpaceScreenSpec> {
        vec![SpaceScreenSpec {
            id: "coding".to_owned(),
            label: "Coding".to_owned(),
            route: "/spaces/coding".to_owned(),
            icon: "code".to_owned(),
        }]
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
