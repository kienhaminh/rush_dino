use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::PathBuf,
    sync::{Arc, RwLock},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

use rushdino_common::{
    error::RefusalKind,
    skill_format::{self, Frontmatter, SkillDocument},
    AppError, Result,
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

struct DiskSkillsCache {
    dir_mtime: Option<SystemTime>,
    skill_mtimes: BTreeMap<String, Option<SystemTime>>,
    skills: Vec<Skill>,
}

#[derive(Clone)]
pub struct SkillManager {
    skills_dir: PathBuf,
    /// Installed skills the live configuration leaves out of the prompt.
    disabled: Vec<String>,
    /// Transient skills contributed by currently enabled Spaces: `(space_id, skill)`.
    space_skills: Arc<RwLock<Vec<(String, Skill)>>>,
    /// Cached on-disk skills, invalidated on `save`/`delete` or mtime change.
    disk_cache: Arc<RwLock<Option<DiskSkillsCache>>>,
}

impl SkillManager {
    pub fn new(skills_dir: PathBuf) -> Self {
        Self {
            skills_dir,
            disabled: Vec::new(),
            space_skills: Arc::new(RwLock::new(Vec::new())),
            disk_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn set_space_skills(&self, skills: Vec<(String, Skill)>) {
        *self
            .space_skills
            .write()
            .expect("space skills lock poisoned") = skills;
    }

    pub fn space_owner(&self, name: &str) -> Option<String> {
        if self.skills_dir.join(name).join("SKILL.md").exists() {
            return None;
        }
        self.space_skills
            .read()
            .expect("space skills lock poisoned")
            .iter()
            .find(|(_, skill)| skill.name == name)
            .map(|(space_id, _)| space_id.clone())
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
        match fs::read_to_string(path) {
            Ok(content) => skill_format::parse_installed(name, &content).map(Skill::from_document),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Some((_, skill)) = self
                    .space_skills
                    .read()
                    .expect("space skills lock poisoned")
                    .iter()
                    .find(|(_, skill)| skill.name == name)
                {
                    return Ok(skill.clone());
                }
                Err(error.into())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Loads one enabled skill as a bounded, path-stable snapshot for agent tools.
    pub fn snapshot(&self, name: &str) -> Result<LoadedSkill> {
        skill_format::validate_name(name)?;
        if self.is_disabled(name) {
            return Err(AppError::Validation(format!("skill {name} is disabled")));
        }

        match self.read_document(name) {
            Ok((document, path, bytes)) => Ok(LoadedSkill {
                name: document.frontmatter.name,
                description: document.frontmatter.description,
                instructions: document.body,
                path: path.to_string_lossy().into_owned(),
                hash: rushdino_common::digest::sha256_hex(bytes),
            }),
            Err(AppError::Validation(message)) if message.contains("not installed") => {
                if let Some((space_id, skill)) = self
                    .space_skills
                    .read()
                    .expect("space skills lock poisoned")
                    .iter()
                    .find(|(_, skill)| skill.name == name)
                {
                    return Ok(LoadedSkill {
                        name: skill.name.clone(),
                        description: skill.description.clone(),
                        instructions: skill.instructions.clone(),
                        path: format!("space:{space_id}/skills/{}/SKILL.md", skill.name),
                        hash: rushdino_common::digest::sha256_hex(skill.instructions.as_bytes()),
                    });
                }
                Err(AppError::Validation(message))
            }
            Err(error) => Err(error),
        }
    }

    /// Searches current skill files and returns only deterministic, lightweight summaries.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SkillSummary>> {
        let query = query.trim();
        if query.is_empty() {
            return Err(AppError::Validation(
                "query must be a nonempty string".into(),
            ));
        }
        if query.chars().count() > MAX_SEARCH_QUERY_CHARS {
            return Err(AppError::Validation(format!(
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
            return Err(AppError::Validation(
                "query must contain at least one letter or digit".into(),
            ));
        }

        let mut names = Vec::new();
        match fs::read_dir(&self.skills_dir) {
            Ok(entries) => {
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
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        names.sort();

        let normalized_query = query.to_lowercase();
        let mut seen = HashSet::new();
        let mut matches = Vec::new();
        for name in names {
            let (document, _, _) = match self.read_document(&name) {
                Ok(document) => document,
                Err(error) => {
                    tracing::debug!(skill = %name, error = %error, "skill skipped during search");
                    continue;
                }
            };
            seen.insert(document.frontmatter.name.clone());
            let name_lower = document.frontmatter.name.to_lowercase();
            let description_lower = document.frontmatter.description.to_lowercase();
            let score = score_skill(&normalized_query, &terms, &name_lower, &description_lower);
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
        let space_skills = self
            .space_skills
            .read()
            .expect("space skills lock poisoned")
            .clone();
        for (_, skill) in space_skills {
            if self.is_disabled(&skill.name) || !seen.insert(skill.name.clone()) {
                continue;
            }
            let name_lower = skill.name.to_lowercase();
            let description_lower = skill.description.to_lowercase();
            let score = score_skill(&normalized_query, &terms, &name_lower, &description_lower);
            if score > 0 {
                matches.push((
                    score,
                    SkillSummary {
                        name: skill.name,
                        description: skill.description,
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
        if let Some(owner) = self.space_owner(&skill.name) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "skill `{}` is owned by space `{owner}` and cannot be overwritten",
                    skill.name
                ),
            });
        }
        let content = skill_format::format(&skill.to_document())?;
        let dir = self.skills_dir.join(&skill.name);
        fs::create_dir_all(&dir)?;
        let path = dir.join("SKILL.md");
        fs::write(&path, content)?;
        *self.disk_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(path)
    }

    fn current_dir_mtime(&self) -> Option<SystemTime> {
        fs::metadata(&self.skills_dir)
            .and_then(|meta| meta.modified())
            .ok()
    }

    fn cached_disk_skills(&self) -> Option<Vec<Skill>> {
        let dir_mtime = self.current_dir_mtime();
        let guard = self.disk_cache.read().unwrap_or_else(|e| e.into_inner());
        let cached = guard.as_ref()?;
        if cached.dir_mtime != dir_mtime {
            return None;
        }
        for (dir_name, cached_mtime) in &cached.skill_mtimes {
            let current = fs::metadata(self.skills_dir.join(dir_name).join("SKILL.md"))
                .and_then(|meta| meta.modified())
                .ok();
            if current != *cached_mtime {
                return None;
            }
        }
        Some(cached.skills.clone())
    }

    pub fn list(&self) -> Result<Vec<Skill>> {
        let disk_skills = if let Some(cached) = self.cached_disk_skills() {
            cached
        } else {
            let dir_mtime = self.current_dir_mtime();
            let mut skills = Vec::new();
            let mut skill_mtimes = BTreeMap::new();
            match fs::read_dir(&self.skills_dir) {
                Ok(entries) => {
                    for entry in entries {
                        let entry = entry?;
                        if !entry.path().is_dir() {
                            continue;
                        }
                        let skill_path = entry.path().join("SKILL.md");
                        let mtime = fs::metadata(&skill_path)
                            .and_then(|meta| meta.modified())
                            .ok();
                        let Ok(content) = fs::read_to_string(&skill_path) else {
                            continue;
                        };
                        let dir_name = entry.file_name().to_string_lossy().into_owned();
                        skill_mtimes.insert(dir_name.clone(), mtime);
                        match skill_format::parse_installed(&dir_name, &content) {
                            Ok(document) => {
                                skills.push(Skill::from_document(document));
                            }
                            Err(error) => {
                                tracing::warn!(path = %skill_path.display(), "skill not loaded: {error}")
                            }
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            *self.disk_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(DiskSkillsCache {
                dir_mtime,
                skill_mtimes,
                skills: skills.clone(),
            });
            skills
        };

        let mut seen: HashSet<String> = disk_skills.iter().map(|s| s.name.clone()).collect();
        let mut skills = disk_skills;
        let space_skills = self
            .space_skills
            .read()
            .expect("space skills lock poisoned")
            .clone();
        for (_, skill) in space_skills {
            if seen.insert(skill.name.clone()) {
                skills.push(skill);
            }
        }
        Ok(skills)
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        skill_format::validate_name(name)?;
        if let Some(owner) = self.space_owner(name) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "skill `{name}` is owned by space `{owner}` and cannot be deleted"
                ),
            });
        }
        let dir = self.skills_dir.join(name);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        *self.disk_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }
}

fn score_skill(
    normalized_query: &str,
    terms: &[String],
    name_lower: &str,
    description_lower: &str,
) -> usize {
    if name_lower == normalized_query {
        usize::MAX
    } else {
        terms.iter().fold(0, |score, term| {
            score
                + usize::from(name_lower.contains(term)) * 3
                + usize::from(description_lower.contains(term))
        })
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
