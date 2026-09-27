use std::{collections::BTreeMap, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use rushdino_common::{
    skill_format::{self, Frontmatter, SkillDocument},
    Result,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub compatibility: Option<String>,
}

impl Skill {
    fn from_document(document: SkillDocument) -> Self {
        let tools = document.frontmatter.tools();
        let Frontmatter {
            name,
            description,
            license,
            compatibility,
            metadata,
            ..
        } = document.frontmatter;
        Self {
            name,
            description,
            instructions: document.body,
            tools,
            metadata,
            license,
            compatibility,
        }
    }

    fn to_document(&self) -> SkillDocument {
        SkillDocument {
            frontmatter: Frontmatter {
                name: self.name.clone(),
                description: self.description.clone(),
                license: self.license.clone(),
                compatibility: self.compatibility.clone(),
                metadata: self.metadata.clone(),
                allowed_tools: self
                    .tools
                    .as_ref()
                    .filter(|tools| !tools.is_empty())
                    .map(|tools| tools.join(" ")),
            },
            body: self.instructions.clone(),
        }
    }
}

#[derive(Clone)]
pub struct SkillManager {
    skills_dir: PathBuf,
    /// Installed skills the live configuration leaves out of the prompt.
    disabled: Vec<String>,
}

impl SkillManager {
    pub fn new(skills_dir: PathBuf) -> Self {
        Self {
            skills_dir,
            disabled: Vec::new(),
        }
    }

    pub fn with_disabled(mut self, disabled: Vec<String>) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled.iter().any(|disabled| disabled == name)
    }

    pub fn load(&self, name: &str) -> Result<Skill> {
        skill_format::validate_name(name)?;
        let path = self.skills_dir.join(name).join("SKILL.md");
        let content = fs::read_to_string(path)?;
        skill_format::parse_installed(name, &content).map(Skill::from_document)
    }

    pub fn save(&self, skill: &Skill) -> Result<PathBuf> {
        let content = skill_format::format(&skill.to_document())?;
        let dir = self.skills_dir.join(&skill.name);
        fs::create_dir_all(&dir)?;
        let path = dir.join("SKILL.md");
        fs::write(&path, content)?;
        Ok(path)
    }

    pub fn list(&self) -> Result<Vec<Skill>> {
        let mut skills = Vec::new();
        for entry in fs::read_dir(&self.skills_dir)? {
            let entry = entry?;
            if !entry.path().is_dir() {
                continue;
            }
            let skill_path = entry.path().join("SKILL.md");
            let Ok(content) = fs::read_to_string(&skill_path) else {
                continue;
            };
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            match skill_format::parse_installed(&dir_name, &content) {
                Ok(document) => skills.push(Skill::from_document(document)),
                Err(error) => {
                    tracing::warn!(path = %skill_path.display(), "skill not loaded: {error}")
                }
            }
        }
        Ok(skills)
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        skill_format::validate_name(name)?;
        let dir = self.skills_dir.join(name);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}
