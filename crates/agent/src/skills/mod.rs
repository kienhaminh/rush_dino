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
    skill_format::{self, Frontmatter, SkillDocument},
    AppError, Result,
};

const MAX_SKILL_FILE_BYTES: u64 = 128 * 1024;
const MAX_SEARCH_RESULTS: usize = 10;
const MAX_SEARCH_QUERY_CHARS: usize = 1024;

type LoadedSkillDocument = (SkillDocument, PathBuf, Vec<u8>, Option<String>);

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
    /// Plugin ID owning this skill when installed via a plugin package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<rushdino_common::skill_format::PlaybookMeta>,
    /// Plugin ID owning this skill when installed via a plugin package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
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
        let playbook = document.frontmatter.playbook();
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
            playbook,
            plugin_id: None,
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
    plugins_dir_mtime: Option<SystemTime>,
    plugin_dir_mtimes: BTreeMap<String, Option<SystemTime>>,
    skill_mtimes: BTreeMap<PathBuf, Option<SystemTime>>,
    skills: Vec<Skill>,
}

#[derive(Clone)]
pub struct SkillManager {
    skills_dir: PathBuf,
    plugins_dir: Option<PathBuf>,
    /// Installed skills the live configuration leaves out of the prompt.
    disabled: Vec<String>,
    /// Cached on-disk skills, invalidated on `save`/`delete` or mtime change.
    disk_cache: Arc<RwLock<Option<DiskSkillsCache>>>,
}

impl SkillManager {
    pub fn new(skills_dir: PathBuf) -> Self {
        let plugins_dir = skills_dir.parent().map(|parent| parent.join("plugins"));
        Self {
            skills_dir,
            plugins_dir,
            disabled: Vec::new(),
            disk_cache: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_plugins_dir(mut self, dir: PathBuf) -> Self {
        self.plugins_dir = Some(dir);
        self
    }

    pub fn with_disabled(mut self, disabled: Vec<String>) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled.iter().any(|disabled| disabled == name)
    }

    /// Enabled plugin `(plugin_id, plugin_skills_dir)` pairs, in sorted order.
    fn enabled_plugin_skill_dirs(&self) -> Vec<(String, PathBuf)> {
        let Some(plugins_dir) = &self.plugins_dir else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(plugins_dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(plugin_id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if skill_format::validate_name(&plugin_id).is_err() {
                continue;
            }
            if path.join(".disabled").exists() {
                continue;
            }
            let skills_subdir = path.join("skills");
            if skills_subdir.is_dir() {
                out.push((plugin_id, skills_subdir));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn load(&self, name: &str) -> Result<Skill> {
        let (document, _, _, plugin_id) = self.read_document(name)?;
        let mut skill = Skill::from_document(document);
        skill.plugin_id = plugin_id;
        Ok(skill)
    }

    /// Loads one enabled skill as a bounded, path-stable snapshot for agent tools.
    pub fn snapshot(&self, name: &str) -> Result<LoadedSkill> {
        self.snapshot_if_installed(name)?
            .ok_or_else(|| AppError::Validation(format!("skill {name} is not installed")))
    }

    /// Loads one enabled skill if installed on disk, returning `Ok(None)` when absent.
    /// Still returns `Err` for invalid names, disabled skills, escapes, or malformed files.
    pub fn snapshot_if_installed(&self, name: &str) -> Result<Option<LoadedSkill>> {
        skill_format::validate_name(name)?;
        if self.is_disabled(name) {
            return Err(AppError::Validation(format!("skill {name} is disabled")));
        }

        let Some((document, path, bytes, _)) = self.read_document_if_installed(name)? else {
            return Ok(None);
        };
        Ok(Some(LoadedSkill {
            name: document.frontmatter.name,
            description: document.frontmatter.description,
            instructions: document.body,
            path: path.to_string_lossy().into_owned(),
            hash: rushdino_common::digest::sha256_hex(bytes),
        }))
    }

    /// Returns `true` when `name` is an enabled playbook skill marked `read_only: "true"`.
    pub fn is_read_only_playbook(&self, name: &str) -> bool {
        self.read_document(name)
            .ok()
            .and_then(|(doc, _, _, _)| doc.frontmatter.playbook())
            .is_some_and(|meta| meta.read_only)
    }

    /// Searches current skill files and returns only deterministic, lightweight summaries.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SkillSummary>> {
        self.search_query(&SkillQuery::parse(query)?, limit)
    }

    pub(crate) fn search_query(
        &self,
        query: &SkillQuery,
        limit: usize,
    ) -> Result<Vec<SkillSummary>> {
        let mut seen = std::collections::BTreeSet::new();
        let mut roots: Vec<PathBuf> = vec![self.skills_dir.clone()];
        roots.extend(
            self.enabled_plugin_skill_dirs()
                .into_iter()
                .map(|(_, dir)| dir),
        );
        for root in roots {
            match fs::read_dir(&root) {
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
                            seen.insert(name);
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        let names: Vec<String> = seen.into_iter().collect();

        let mut matches = Vec::new();
        for name in names {
            let (document, _, _, plugin_id) = match self.read_document(&name) {
                Ok(document) => document,
                Err(error) => {
                    tracing::debug!(skill = %name, error = %error, "skill skipped during search");
                    continue;
                }
            };
            let score = query.score(
                &document.frontmatter.name,
                &document.frontmatter.description,
                document
                    .frontmatter
                    .metadata
                    .get("tags")
                    .map(String::as_str),
            );
            if score > 0 {
                matches.push((
                    score,
                    SkillSummary {
                        name: document.frontmatter.name.clone(),
                        description: document.frontmatter.description.clone(),
                        playbook: document.frontmatter.playbook(),
                        plugin_id,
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

    fn read_document(&self, name: &str) -> Result<LoadedSkillDocument> {
        self.read_document_if_installed(name)?
            .ok_or_else(|| AppError::Validation(format!("skill {name} is not installed")))
    }

    fn read_document_from_root(
        root_dir: &std::path::Path,
        name: &str,
    ) -> Result<Option<(SkillDocument, PathBuf, Vec<u8>)>> {
        let root = match root_dir.canonicalize() {
            Ok(root) => root,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(skill_io_error(name, error)),
        };
        let path = match root_dir.join(name).join("SKILL.md").canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(skill_io_error(name, error)),
        };
        if !path.starts_with(&root) {
            return Err(rushdino_common::AppError::Validation(format!(
                "skill {name} resolves outside the skills directory"
            )));
        }

        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(skill_io_error(name, error)),
        };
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
        Ok(Some((document, path, bytes)))
    }

    fn read_document_if_installed(&self, name: &str) -> Result<Option<LoadedSkillDocument>> {
        skill_format::validate_name(name)?;
        if let Some((doc, path, bytes)) = Self::read_document_from_root(&self.skills_dir, name)? {
            return Ok(Some((doc, path, bytes, None)));
        }
        for (plugin_id, root) in self.enabled_plugin_skill_dirs() {
            if let Some((doc, path, bytes)) = Self::read_document_from_root(&root, name)? {
                return Ok(Some((doc, path, bytes, Some(plugin_id))));
            }
        }
        Ok(None)
    }

    pub fn save(&self, skill: &Skill) -> Result<PathBuf> {
        let content = skill_format::format(&skill.to_document())?;
        let dir = self.skills_dir.join(&skill.name);
        fs::create_dir_all(&dir)?;
        let path = dir.join("SKILL.md");
        fs::write(&path, content)?;
        self.invalidate_cache();
        Ok(path)
    }

    /// Invalidates the cached skill list (called after plugin or skill mutations).
    pub fn invalidate_cache(&self) {
        *self.disk_cache.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn dir_mtime(path: &std::path::Path) -> Option<SystemTime> {
        fs::metadata(path).and_then(|meta| meta.modified()).ok()
    }

    fn current_plugin_dir_mtimes(&self) -> BTreeMap<String, Option<SystemTime>> {
        self.enabled_plugin_skill_dirs()
            .into_iter()
            .map(|(plugin_id, skills_dir)| {
                let mtime = Self::dir_mtime(&skills_dir);
                (plugin_id, mtime)
            })
            .collect()
    }

    fn cached_disk_skills(&self) -> Option<Vec<Skill>> {
        let dir_mtime = Self::dir_mtime(&self.skills_dir);
        let plugins_dir_mtime = self.plugins_dir.as_deref().and_then(Self::dir_mtime);
        let plugin_dir_mtimes = self.current_plugin_dir_mtimes();
        let guard = self.disk_cache.read().unwrap_or_else(|e| e.into_inner());
        let cached = guard.as_ref()?;
        if cached.dir_mtime != dir_mtime
            || cached.plugins_dir_mtime != plugins_dir_mtime
            || cached.plugin_dir_mtimes != plugin_dir_mtimes
        {
            return None;
        }
        for (skill_path, cached_mtime) in &cached.skill_mtimes {
            if Self::dir_mtime(skill_path) != *cached_mtime {
                return None;
            }
        }
        Some(cached.skills.clone())
    }

    pub fn list(&self) -> Result<Vec<Skill>> {
        let disk_skills = if let Some(cached) = self.cached_disk_skills() {
            cached
        } else {
            let dir_mtime = Self::dir_mtime(&self.skills_dir);
            let plugins_dir_mtime = self.plugins_dir.as_deref().and_then(Self::dir_mtime);
            let plugin_dirs = self.enabled_plugin_skill_dirs();
            let plugin_dir_mtimes: BTreeMap<String, Option<SystemTime>> = plugin_dirs
                .iter()
                .map(|(id, dir)| (id.clone(), Self::dir_mtime(dir)))
                .collect();
            let mut skills = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            let mut skill_mtimes = BTreeMap::new();

            let mut roots: Vec<(Option<String>, PathBuf)> = vec![(None, self.skills_dir.clone())];
            roots.extend(
                plugin_dirs
                    .into_iter()
                    .map(|(plugin_id, dir)| (Some(plugin_id), dir)),
            );

            for (plugin_id, root) in roots {
                match fs::read_dir(&root) {
                    Ok(entries) => {
                        for entry in entries {
                            let entry = entry?;
                            if !entry.path().is_dir() {
                                continue;
                            }
                            let dir_name = entry.file_name().to_string_lossy().into_owned();
                            if seen.contains(&dir_name) {
                                continue;
                            }
                            let skill_path = entry.path().join("SKILL.md");
                            let mtime = Self::dir_mtime(&skill_path);
                            let Ok(content) = fs::read_to_string(&skill_path) else {
                                continue;
                            };
                            skill_mtimes.insert(skill_path.clone(), mtime);
                            match skill_format::parse_installed(&dir_name, &content) {
                                Ok(document) => {
                                    let mut skill = Skill::from_document(document);
                                    skill.plugin_id = plugin_id.clone();
                                    seen.insert(dir_name);
                                    skills.push(skill);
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
            }
            *self.disk_cache.write().unwrap_or_else(|e| e.into_inner()) = Some(DiskSkillsCache {
                dir_mtime,
                plugins_dir_mtime,
                plugin_dir_mtimes,
                skill_mtimes,
                skills: skills.clone(),
            });
            skills
        };

        Ok(disk_skills)
    }

    pub fn delete(&self, name: &str) -> Result<()> {
        skill_format::validate_name(name)?;
        let dir = self.skills_dir.join(name);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        self.invalidate_cache();
        Ok(())
    }
}

pub(crate) struct SkillQuery {
    normalized: String,
    terms: HashSet<String>,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

impl SkillQuery {
    pub(crate) fn parse(query: &str) -> Result<Self> {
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
        let normalized = query.to_lowercase();
        let terms: HashSet<_> = words(&normalized).map(str::to_owned).collect();
        if terms.is_empty() {
            return Err(AppError::Validation(
                "query must contain at least one letter or digit".into(),
            ));
        }
        Ok(Self { normalized, terms })
    }

    pub(crate) fn score(&self, name: &str, description: &str, tags: Option<&str>) -> usize {
        let name = name.to_lowercase();
        if name == self.normalized {
            return usize::MAX;
        }

        // Tags supplement the description. Repeating a word in either field adds no weight.
        let description = description.to_lowercase();
        let tags = tags.unwrap_or_default().to_lowercase();
        let matches = |word: &&str| self.terms.contains(*word);
        let name_hits: HashSet<_> = words(&name).filter(matches).collect();
        let detail_hits: HashSet<_> = words(&description)
            .chain(words(&tags))
            .filter(matches)
            .collect();
        3 * name_hits.len() + detail_hits.len()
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
