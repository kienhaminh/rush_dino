//! Skill Markdown parsing, search ranking, safe reference loading, and prompt index formatting.
use std::{
    fs,
    path::{Component, Path},
};

use rushdino_common::{AppError, Result};

use super::{
    builtin::{BuiltinFile, BuiltinPlugin, BuiltinSkill},
    manifest::is_valid_id,
    types::{NewSkill, SkillRecord},
};
use crate::constants::{
    SKILL_MAX_BODY_CHARS, SKILL_MAX_DESC_CHARS, SKILL_MAX_NAME_CHARS, SKILL_PROMPT_INDEX_LIMIT,
};

/// Formats active skills into a compact 1-line-per-skill `[Available skills]` context block.
pub fn format_skills_block(skills: &[SkillRecord]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut out = String::from("[Available skills]\n");
    for skill in skills.iter().take(SKILL_PROMPT_INDEX_LIMIT) {
        let desc = skill.description.trim();
        if desc.is_empty() {
            out.push_str(&format!("- {}\n", skill.name));
        } else {
            out.push_str(&format!("- {}: {}\n", skill.name, desc));
        }
    }
    if out.ends_with('\n') {
        out.pop();
    }
    Some(out)
}

pub(crate) fn load_skills_from_dir(
    root: &Path,
    plugin_id: Option<&str>,
    is_built_in_fn: impl Fn(&str) -> bool,
) -> Vec<SkillRecord> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let skill_md = path.join("SKILL.md");
        let Ok(raw) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let folder = entry.file_name().to_string_lossy().into_owned();
        let parsed = parse_skill_markdown(&folder, &raw);
        let references = list_disk_references(&path);
        let is_built_in = is_built_in_fn(&parsed.name);
        out.push(SkillRecord {
            name: parsed.name,
            description: parsed.description,
            instructions: parsed.body,
            path: skill_md.display().to_string(),
            category: parsed.category,
            tags: parsed.tags,
            tools: parsed.tools,
            is_built_in,
            enabled: true,
            plugin_id: plugin_id.map(str::to_owned),
            references,
        });
    }
    out
}

pub(crate) fn load_builtin_core_skill(skill: &BuiltinSkill) -> Option<SkillRecord> {
    skill_record_from_embedded(
        skill.name,
        skill.files,
        "",
        &format!("builtin://core/{}/SKILL.md", skill.name),
        None,
    )
}

pub(crate) fn read_builtin_core_skill_file(
    skill: &BuiltinSkill,
    rel_file: Option<&str>,
) -> Result<String> {
    read_embedded_file(skill.files, "", rel_file)
}

pub(crate) fn load_builtin_plugin_skills(plugin: &BuiltinPlugin) -> Vec<SkillRecord> {
    plugin
        .skills
        .iter()
        .filter_map(|&skill_name| {
            let prefix = format!("skills/{skill_name}/");
            skill_record_from_embedded(
                skill_name,
                plugin.files,
                &prefix,
                &format!("builtin://{}/{prefix}SKILL.md", plugin.id),
                Some(plugin.id.to_owned()),
            )
        })
        .collect()
}

pub(crate) fn read_builtin_skill_file(
    plugin: &BuiltinPlugin,
    skill_name: &str,
    rel_file: Option<&str>,
) -> Result<String> {
    let prefix = format!("skills/{skill_name}/");
    read_embedded_file(plugin.files, &prefix, rel_file)
}

fn skill_record_from_embedded(
    fallback_name: &str,
    files: &[BuiltinFile],
    prefix: &str,
    virtual_path: &str,
    plugin_id: Option<String>,
) -> Option<SkillRecord> {
    let skill_md_path = format!("{prefix}SKILL.md");
    let file = files.iter().find(|f| f.path == skill_md_path)?;
    let raw = String::from_utf8_lossy(file.contents);
    let parsed = parse_skill_markdown(fallback_name, &raw);
    let mut references: Vec<String> = files
        .iter()
        .filter_map(|f| f.path.strip_prefix(prefix))
        .filter(|rel| *rel != "SKILL.md")
        .map(str::to_owned)
        .collect();
    references.sort();
    Some(SkillRecord {
        name: parsed.name,
        description: parsed.description,
        instructions: parsed.body,
        path: virtual_path.to_owned(),
        category: parsed.category,
        tags: parsed.tags,
        tools: parsed.tools,
        is_built_in: true,
        enabled: true,
        plugin_id,
        references,
    })
}

fn read_embedded_file(
    files: &[BuiltinFile],
    prefix: &str,
    rel_file: Option<&str>,
) -> Result<String> {
    let target = match rel_file {
        Some(rel) => format!("{prefix}{}", validate_relative_file(rel)?),
        None => format!("{prefix}SKILL.md"),
    };
    let file = files
        .iter()
        .find(|f| f.path == target)
        .ok_or_else(|| AppError::NotFound(format!("skill file '{target}' not found")))?;
    Ok(String::from_utf8_lossy(file.contents).into_owned())
}

pub(crate) fn read_disk_skill_file(skill_md_path: &Path, rel_file: Option<&str>) -> Result<String> {
    let target = match rel_file {
        Some(rel) => {
            let clean = validate_relative_file(rel)?;
            let skill_dir = skill_md_path
                .parent()
                .ok_or_else(|| AppError::NotFound("invalid skill directory".into()))?;
            skill_dir.join(clean)
        }
        None => skill_md_path.to_path_buf(),
    };
    fs::read_to_string(&target)
        .map_err(|_| AppError::NotFound(format!("skill file '{}' not found", target.display())))
}

pub(crate) fn search_skills(
    skills: Vec<SkillRecord>,
    query: &str,
    limit: usize,
) -> Vec<SkillRecord> {
    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect();
    if tokens.is_empty() {
        return skills.into_iter().take(limit).collect();
    }

    let mut scored: Vec<(usize, SkillRecord)> = skills
        .into_iter()
        .filter_map(|skill| {
            let name_lc = skill.name.to_lowercase();
            let desc_lc = skill.description.to_lowercase();
            let cat_lc = skill.category.to_lowercase();
            let tags_lc: Vec<String> = skill.tags.iter().map(|t| t.to_lowercase()).collect();

            let mut score = 0usize;
            for tok in &tokens {
                if name_lc.contains(tok) {
                    score += 4;
                }
                if tags_lc.iter().any(|t| t.contains(tok)) {
                    score += 3;
                }
                if desc_lc.contains(tok) {
                    score += 2;
                }
                if cat_lc.contains(tok) {
                    score += 1;
                }
            }
            (score > 0).then_some((score, skill))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, skill)| skill)
        .collect()
}

pub(crate) fn save_user_skill(skills_dir: &Path, input: NewSkill) -> Result<SkillRecord> {
    let name = validate_skill_name(&input.name)?;
    let description = validate_length("description", &input.description, SKILL_MAX_DESC_CHARS)?;
    let instructions = validate_length("instructions", &input.instructions, SKILL_MAX_BODY_CHARS)?;
    let category = input
        .category
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let tags: Vec<String> = input
        .tags
        .into_iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();

    let mut content = format!("---\nname: {name}\ndescription: {description}\n");
    if category.is_some() || !tags.is_empty() {
        content.push_str("metadata:\n");
        if let Some(cat) = &category {
            content.push_str(&format!("  category: {cat}\n"));
        }
        if !tags.is_empty() {
            content.push_str(&format!("  tags: {}\n", tags.join(", ")));
        }
    }
    content.push_str("---\n\n");
    content.push_str(&instructions);
    if !content.ends_with('\n') {
        content.push('\n');
    }

    let dir = skills_dir.join(&name);
    fs::create_dir_all(&dir)?;
    let skill_md = dir.join("SKILL.md");
    fs::write(&skill_md, content)?;

    Ok(SkillRecord {
        name,
        description,
        instructions,
        path: skill_md.display().to_string(),
        category: category.unwrap_or_default(),
        tags,
        tools: Vec::new(),
        is_built_in: false,
        enabled: true,
        plugin_id: None,
        references: list_disk_references(&dir),
    })
}

pub(crate) fn delete_user_skill(skills_dir: &Path, name: &str) -> Result<()> {
    let name = validate_skill_name(name)?;
    let dir = skills_dir.join(&name);
    if !dir.exists() {
        return Err(AppError::NotFound(format!("skill '{name}' not found")));
    }
    fs::remove_dir_all(&dir)?;
    Ok(())
}

pub(crate) fn validate_skill_name(raw: &str) -> Result<String> {
    let name = raw.trim().to_ascii_lowercase();
    if !is_valid_id(&name) {
        return Err(AppError::Validation(format!(
            "invalid skill name '{raw}' (use 1-{SKILL_MAX_NAME_CHARS} lowercase letters, digits, or '-')"
        )));
    }
    Ok(name)
}

fn validate_length(field: &str, raw: &str, max: usize) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!(
            "skill {field} must not be empty"
        )));
    }
    if trimmed.chars().count() > max {
        return Err(AppError::Validation(format!(
            "skill {field} exceeds {max} chars"
        )));
    }
    Ok(trimmed.to_owned())
}

fn validate_relative_file(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(AppError::Validation(
            "invalid relative skill file path".into(),
        ));
    }
    let path = Path::new(trimmed);
    let mut clean = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::Validation(
                    "skill file path must stay inside the skill directory".into(),
                ));
            }
        }
    }
    if clean.is_empty() {
        return Err(AppError::Validation(
            "invalid relative skill file path".into(),
        ));
    }
    Ok(clean.join("/"))
}

struct ParsedSkill {
    name: String,
    description: String,
    category: String,
    tags: Vec<String>,
    tools: Vec<String>,
    body: String,
}

fn parse_skill_markdown(fallback_name: &str, raw: &str) -> ParsedSkill {
    let normalized = raw.replace("\r\n", "\n");
    let (frontmatter, body) = if let Some(rest) = normalized.strip_prefix("---\n") {
        if let Some((fm, tail)) = rest.split_once("\n---\n") {
            (fm, tail.trim())
        } else if let Some(fm) = rest.strip_suffix("\n---") {
            (fm, "")
        } else {
            ("", normalized.trim())
        }
    } else {
        ("", normalized.trim())
    };

    let mut name = fallback_name.to_owned();
    let mut description = String::new();
    let mut category = String::new();
    let mut tags = Vec::new();
    let mut tools = Vec::new();

    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = unquote(val.trim());
        match key {
            "name" if !val.is_empty() => name = val.to_owned(),
            "description" => description = val.to_owned(),
            "category" => category = val.to_owned(),
            "tags" => {
                tags = val
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "tools" => {
                tools = val
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|s| unquote(s.trim()).to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "allowed-tools" => {
                tools = val
                    .split_whitespace()
                    .map(str::to_owned)
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            _ => {}
        }
    }

    ParsedSkill {
        name,
        description,
        category,
        tags,
        tools,
        body: body.to_owned(),
    }
}

fn unquote(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(raw)
}

fn list_disk_references(skill_dir: &Path) -> Vec<String> {
    let ref_dir = skill_dir.join("references");
    if !ref_dir.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    collect_disk_references(skill_dir, &ref_dir, &mut out);
    out.sort();
    out
}

fn collect_disk_references(skill_dir: &Path, current: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_disk_references(skill_dir, &path, out);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(skill_dir)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}
