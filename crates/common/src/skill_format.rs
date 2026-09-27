//! `SKILL.md` in the Agent Skills format: YAML frontmatter with `name`,
//! `description` and the optional `license`, `compatibility`, `metadata` and
//! `allowed-tools`, then the Markdown instructions.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{AppError, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frontmatter {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Space-separated tool names.
    #[serde(
        default,
        rename = "allowed-tools",
        skip_serializing_if = "Option::is_none"
    )]
    pub allowed_tools: Option<String>,
}

impl Frontmatter {
    pub fn tools(&self) -> Option<Vec<String>> {
        self.allowed_tools
            .as_deref()
            .map(|tools| tools.split_whitespace().map(str::to_owned).collect())
            .filter(|tools: &Vec<String>| !tools.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDocument {
    pub frontmatter: Frontmatter,
    pub body: String,
}

fn split(content: &str) -> Result<(&str, &str)> {
    let rest = content
        .strip_prefix("---\n")
        .ok_or_else(|| AppError::Validation("SKILL.md must start with `---` frontmatter".into()))?;
    let close = rest
        .find("\n---")
        .ok_or_else(|| AppError::Validation("SKILL.md frontmatter has no closing `---`".into()))?;
    let after = &rest[close + 4..];
    Ok((&rest[..close], after.strip_prefix('\n').unwrap_or(after)))
}

/// A lowercase name of letters, digits and single hyphens, at most 64 chars.
pub fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "invalid skill name {name:?}: use 1-64 lowercase letters, digits and single hyphens"
        )))
    }
}

fn validate(frontmatter: &Frontmatter) -> Result<()> {
    validate_name(&frontmatter.name)?;
    let description = frontmatter.description.trim();
    if description.is_empty() || description.chars().count() > 1024 {
        return Err(AppError::Validation(format!(
            "skill {}: description must be 1-1024 characters",
            frontmatter.name
        )));
    }
    if frontmatter
        .compatibility
        .as_deref()
        .is_some_and(|c| c.is_empty() || c.chars().count() > 500)
    {
        return Err(AppError::Validation(format!(
            "skill {}: compatibility must be 1-500 characters",
            frontmatter.name
        )));
    }
    Ok(())
}

pub fn parse(content: &str) -> Result<SkillDocument> {
    let (yaml, body) = split(content)?;
    let frontmatter: Frontmatter = serde_yaml::from_str(yaml)
        .map_err(|e| AppError::Validation(format!("SKILL.md frontmatter: {e}")))?;
    validate(&frontmatter)?;
    Ok(SkillDocument {
        frontmatter,
        body: body.trim().to_owned(),
    })
}

/// Parses a skill installed at `<dir>/SKILL.md`, whose name must match `dir`.
pub fn parse_installed(dir_name: &str, content: &str) -> Result<SkillDocument> {
    let document = parse(content)?;
    if document.frontmatter.name != dir_name {
        return Err(AppError::Validation(format!(
            "skill name {:?} does not match its directory {dir_name:?}",
            document.frontmatter.name
        )));
    }
    Ok(document)
}

pub fn format(document: &SkillDocument) -> Result<String> {
    validate(&document.frontmatter)?;
    let yaml = serde_yaml::to_string(&document.frontmatter)
        .map_err(|e| AppError::Agent(format!("SKILL.md frontmatter: {e}")))?;
    Ok(format!("---\n{yaml}---\n\n{}\n", document.body.trim()))
}

/// Rewrites a `SKILL.md` with the pre-standard `tools`, `category` and `tags`
/// keys into the standard format; `None` when it has none of them.
pub fn migrate_legacy(content: &str) -> Option<String> {
    let (yaml, body) = split(content).ok()?;
    let key = |line: &str| {
        line.split_once(':')
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
    };
    let entries: Vec<(String, String)> = yaml
        .lines()
        .filter(|line| !line.starts_with(char::is_whitespace))
        .filter_map(key)
        .collect();
    if !entries
        .iter()
        .any(|(k, _)| matches!(k.as_str(), "tools" | "category" | "tags"))
    {
        return None;
    }
    let mut frontmatter = Frontmatter::default();
    fn list(v: &str) -> Vec<&str> {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    }
    for (k, v) in entries {
        match k.as_str() {
            "name" => frontmatter.name = v,
            "description" => frontmatter.description = v,
            "license" => frontmatter.license = Some(v),
            "tools" if !list(&v).is_empty() => frontmatter.allowed_tools = Some(list(&v).join(" ")),
            "category" if !v.is_empty() => {
                frontmatter.metadata.insert("category".into(), v);
            }
            "tags" if !list(&v).is_empty() => {
                frontmatter
                    .metadata
                    .insert("tags".into(), list(&v).join(", "));
            }
            _ => {}
        }
    }
    format(&SkillDocument {
        frontmatter,
        body: body.to_owned(),
    })
    .ok()
}
