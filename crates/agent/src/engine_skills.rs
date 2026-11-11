use std::path::PathBuf;

use rushdino_common::Result;

use crate::skill_manager::Skill;

impl crate::engine::AgentEngine {
    pub fn list_skills(&self) -> Result<Vec<Skill>> {
        self.skill_manager.list()
    }

    pub fn save_skill(&self, skill: &Skill) -> Result<PathBuf> {
        let path = self.skill_manager.save(skill)?;
        self.invalidate_pending_epoch_cache();
        Ok(path)
    }

    pub fn delete_skill(&self, name: &str) -> Result<()> {
        self.skill_manager.delete(name)?;
        self.invalidate_pending_epoch_cache();
        Ok(())
    }

    /// The skills a run was asked to load: at most 8 distinct, each installed and enabled.
    pub fn select_run_skills(
        &self,
        names: Vec<String>,
    ) -> Result<Vec<crate::skill_manager::LoadedSkill>> {
        let mut seen = std::collections::HashSet::new();
        let names: Vec<_> = names
            .into_iter()
            .filter(|name| seen.insert(name.clone()))
            .collect();
        if names.len() > 8 {
            return Err(rushdino_common::AppError::Validation(
                "At most 8 skills can be selected for a run".into(),
            ));
        }
        let mut selected = Vec::with_capacity(names.len());
        for name in names {
            let skill = self
                .skill_manager()
                .snapshot(&name)
                .map_err(|error| match error {
                    rushdino_common::AppError::Io(io_error)
                        if io_error.kind() == std::io::ErrorKind::NotFound =>
                    {
                        rushdino_common::AppError::Validation(format!(
                            "Selected skill '{name}' was not found"
                        ))
                    }
                    rushdino_common::AppError::Validation(message)
                        if message.contains("is disabled") =>
                    {
                        rushdino_common::AppError::Validation(format!(
                            "Selected skill '{name}' is disabled"
                        ))
                    }
                    rushdino_common::AppError::Validation(message)
                        if message.contains("not installed") =>
                    {
                        rushdino_common::AppError::Validation(format!(
                            "Selected skill '{name}' was not found"
                        ))
                    }
                    rushdino_common::AppError::Validation(message) => {
                        rushdino_common::AppError::Validation(format!(
                            "Selected skill '{name}' is invalid: {message}"
                        ))
                    }
                    other => other,
                })?;
            selected.push(skill);
        }
        Ok(selected)
    }
}
