use std::{collections::BTreeMap, fs, io::Read, path::PathBuf};

use serde::{Deserialize, Serialize};

use rushdino_common::{
    skill_format::{self, Frontmatter, SkillDocument},
    Result,
};

const MAX_SKILL_FILE_BYTES: u64 = 128 * 1024;
const MAX_SEARCH_RESULTS: usize = 10;
const MAX_SEARCH_QUERY_CHARS: usize = 1024;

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoadedSkill {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub hash: String,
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

    /// Loads one enabled skill as a bounded, path-stable snapshot for agent tools.
    pub fn snapshot(&self, name: &str) -> Result<LoadedSkill> {
        skill_format::validate_name(name)?;
        if self.is_disabled(name) {
            return Err(rushdino_common::AppError::Validation(format!(
                "skill {name} is disabled"
            )));
        }

        let (document, path, bytes) = self.read_document(name)?;
        Ok(LoadedSkill {
            name: document.frontmatter.name,
            description: document.frontmatter.description,
            instructions: document.body,
            path: path.to_string_lossy().into_owned(),
            hash: rushdino_common::digest::sha256_hex(bytes),
        })
    }

    /// Searches current skill files and returns only deterministic, lightweight summaries.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SkillSummary>> {
        let query = query.trim();
        if query.is_empty() {
            return Err(rushdino_common::AppError::Validation(
                "query must be a nonempty string".into(),
            ));
        }
        if query.chars().count() > MAX_SEARCH_QUERY_CHARS {
            return Err(rushdino_common::AppError::Validation(format!(
                "query must be at most {MAX_SEARCH_QUERY_CHARS} characters"
            )));
        }
        let terms: Vec<String> = query
            .to_lowercase()
            .split(|character: char| !character.is_alphanumeric() && character != '-')
            .filter(|term| !term.is_empty())
            .map(str::to_owned)
            .collect();
        if terms.is_empty() {
            return Err(rushdino_common::AppError::Validation(
                "query must contain at least one letter or digit".into(),
            ));
        }

        let entries = match fs::read_dir(&self.skills_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if !entry.path().is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if skill_format::validate_name(&name).is_ok() && !self.is_disabled(&name) {
                names.push(name);
            }
        }
        names.sort();

        let normalized_query = query.to_lowercase();
        let mut matches = Vec::new();
        for name in names {
            let (document, _, _) = match self.read_document(&name) {
                Ok(document) => document,
                Err(error) => {
                    tracing::debug!(skill = %name, error = %error, "skill skipped during search");
                    continue;
                }
            };
            let name_lower = document.frontmatter.name.to_lowercase();
            let description_lower = document.frontmatter.description.to_lowercase();
            let score = if name_lower == normalized_query {
                usize::MAX
            } else {
                terms.iter().fold(0, |score, term| {
                    score
                        + usize::from(name_lower.contains(term)) * 3
                        + usize::from(description_lower.contains(term))
                })
            };
            if score > 0 {
                matches.push((
                    score,
                    SkillSummary {
                        name: document.frontmatter.name,
                        description: document.frontmatter.description,
                    },
                ));
            }
        }

        matches.sort_by(|(a_score, a), (b_score, b)| {
            b_score.cmp(a_score).then_with(|| a.name.cmp(&b.name))
        });
        matches.truncate(limit.min(MAX_SEARCH_RESULTS));
        Ok(matches.into_iter().map(|(_, summary)| summary).collect())
    }

    fn read_document(&self, name: &str) -> Result<(SkillDocument, PathBuf, Vec<u8>)> {
        skill_format::validate_name(name)?;
        let root = self
            .skills_dir
            .canonicalize()
            .map_err(|error| skill_io_error(name, error))?;
        let path = self
            .skills_dir
            .join(name)
            .join("SKILL.md")
            .canonicalize()
            .map_err(|error| skill_io_error(name, error))?;
        if !path.starts_with(&root) {
            return Err(rushdino_common::AppError::Validation(format!(
                "skill {name} resolves outside the skills directory"
            )));
        }

        let file = fs::File::open(&path).map_err(|error| skill_io_error(name, error))?;
        let file_len = file.metadata()?.len();
        if file_len > MAX_SKILL_FILE_BYTES {
            return Err(rushdino_common::AppError::Validation(format!(
                "skill {name} SKILL.md exceeds the 128 KiB size limit"
            )));
        }
        let mut bytes = Vec::with_capacity(file_len as usize);
        file.take(MAX_SKILL_FILE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SKILL_FILE_BYTES {
            return Err(rushdino_common::AppError::Validation(format!(
                "skill {name} SKILL.md exceeds the 128 KiB size limit"
            )));
        }
        let content = std::str::from_utf8(&bytes).map_err(|error| {
            rushdino_common::AppError::Validation(format!(
                "skill {name} SKILL.md is not valid UTF-8: {error}"
            ))
        })?;
        let document = skill_format::parse_installed(name, content)?;
        Ok((document, path, bytes))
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

fn skill_io_error(name: &str, error: std::io::Error) -> rushdino_common::AppError {
    if error.kind() == std::io::ErrorKind::NotFound {
        rushdino_common::AppError::Validation(format!("skill {name} is not installed"))
    } else {
        error.into()
    }
}

#[cfg(test)]
#[path = "skill_manager_tests.rs"]
mod tests;
