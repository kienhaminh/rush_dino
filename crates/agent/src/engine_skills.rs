use std::path::PathBuf;

use rushdino_common::Result;

use crate::skill_manager::Skill;

impl crate::engine::AgentEngine {
    pub fn list_skills(&self) -> Result<Vec<Skill>> {
        self.skill_manager.list()
    }

    pub fn save_skill(&self, skill: &Skill) -> Result<PathBuf> {
        self.skill_manager.save(skill)
    }

    pub fn delete_skill(&self, name: &str) -> Result<()> {
        self.skill_manager.delete(name)
    }
}
