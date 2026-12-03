use rushdino_common::{AppError, Result};

use crate::agent_manager::AgentTemplate;

/// Temperaments handed out when nobody chose one. The `avatar` skill defines what each looks like.
pub const DEFAULT_TEMPERAMENTS: [&str; 10] = [
    "eager",
    "grumpy",
    "diligent",
    "free-spirited",
    "shy",
    "calm",
    "dreamy",
    "mischievous",
    "curious",
    "stern",
];

/// Checks a definition's tools and skills (ADR 0045): a tool the live configuration disables
/// or a skill that is unavailable is refused.
/// Other tool names are dropped when the agent runs, so they are not refused here.
pub fn validate_capabilities(
    registry: &crate::tool_registry::ToolRegistry,
    skills: &crate::skill_manager::SkillManager,
    tools: Option<&str>,
    configured_skills: Option<&str>,
) -> Result<()> {
    let names = |list: Option<&str>| {
        list.unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    if let Some(name) = names(tools)
        .into_iter()
        .find(|name| registry.is_disabled(name))
    {
        return Err(AppError::Validation(format!(
            "tool is unavailable to teammates: {name}"
        )));
    }
    if let Some(name) = names(configured_skills)
        .into_iter()
        .find(|name| skills.is_disabled(name) || skills.load(name).is_err())
    {
        return Err(AppError::Validation(format!(
            "skill is unavailable: {name}"
        )));
    }
    Ok(())
}

/// A stable temperament for `name`, so a teammate created without a chosen one still has one.
pub fn default_temperament(name: &str) -> &'static str {
    let seed = name.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(usize::from(b))
    });
    DEFAULT_TEMPERAMENTS[seed % DEFAULT_TEMPERAMENTS.len()]
}

/// A temperament is one line naming a primary trait, optionally followed by a secondary one.
pub fn validate_temperament(value: &str) -> Result<String> {
    let text = value.trim();
    if text.is_empty() || text.chars().count() > 80 || text.contains(['\n', '\r']) {
        return Err(AppError::Validation(
            "temperament must be one line of 1-80 characters naming a trait, such as \"eager\" or \"khó tính, chăm chỉ\""
                .to_owned(),
        ));
    }
    Ok(text.to_owned())
}

/// A model tier is one of the names in [`ModelTier`], stored in its canonical lower case.
pub fn validate_model_tier(value: &str) -> Result<String> {
    rushdino_providers::ModelTier::parse(value)
        .map(|tier| tier.as_str().to_owned())
        .ok_or_else(|| {
            AppError::Validation(
                "model_tier must be fast (simple, high-volume work), balanced (ordinary work) or deep (deep reasoning or complex coding)"
                    .to_owned(),
            )
        })
}

/// A reasoning effort level is one of `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, or `adaptive`.
pub fn validate_effort(value: &str) -> Result<rushdino_providers::types::ThinkingLevel> {
    rushdino_providers::types::ThinkingLevel::parse(value).ok_or_else(|| {
        AppError::Validation(
            "effort must be off, minimal, low, medium, high, xhigh, max, or adaptive".to_owned(),
        )
    })
}

/// The one rule for changing a personality: an agent is given one once and keeps it. Asking again
/// for the same value is harmless; asking for another is refused. A different personality means
/// removing the agent and creating a new one.
pub fn assign_temperament(name: &str, current: Option<&str>, asked: &str) -> Result<String> {
    let asked = validate_temperament(asked)?;
    match current {
        Some(existing) if existing != asked => Err(AppError::Conflict(format!(
            "agent {name:?} already has the temperament {existing:?}, which never changes; to give the work a different personality, delete the agent (`rushdino agent delete`) and create a new one (`rushdino agent create`)"
        ))),
        _ => Ok(asked),
    }
}

/// Normalize an operator-supplied name into a kebab-case agent id.
pub fn normalize_agent_name(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Resolves a bot's optional `tools` allowlist: non-empty input sets it, an empty/whitespace
/// string clears any prior restriction back to `None` (full tools), and `None` keeps `existing`.
pub fn resolve_configured_tools(requested: Option<&str>, existing: Option<&str>) -> Option<String> {
    match requested {
        Some(raw) => {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        None => existing
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

/// True when this teammate can work local files or structured data.
pub fn teammate_is_data_capable(template: &AgentTemplate) -> bool {
    let trimmed = template.tools.as_deref().map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return true;
    }
    trimmed
        .split(',')
        .map(str::trim)
        .any(|tool| matches!(tool, "read" | "write" | "edit" | "bash" | "glob" | "grep"))
}
