use rushdino_common::{AppError, Result};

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

/// Refuse unavailable configured skills.
pub fn validate_capabilities(
    skills: &crate::skill_manager::SkillManager,
    configured_skills: Option<&str>,
) -> Result<()> {
    if let Some(name) = configured_skills
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .find(|name| skills.is_disabled(name) || skills.load(name).is_err())
    {
        return Err(AppError::Validation(format!(
            "skill is unavailable: {name}. Use an exact installed name from skill_search or omit skills and describe the work in rules."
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

/// Spaced separators that typically mean a role was stuffed into `display_name`.
const ROLE_SEPARATORS: [&str; 6] = [" - ", " – ", " — ", " · ", " | ", ": "];

/// Validates a bot's short personal display name (1–40 chars, single line, no role separator).
pub fn validate_display_name(value: &str) -> Result<String> {
    let text = value.trim();
    if text.is_empty()
        || text.chars().count() > 40
        || text.contains(['\n', '\r'])
        || ROLE_SEPARATORS.iter().any(|sep| text.contains(sep))
    {
        return Err(AppError::Validation(
            "display_name must be a short personal name only (1-40 chars, e.g. \"Minh\"), without a role separator; put the position tag in team_role and duties in description/rules"
                .to_owned(),
        ));
    }
    Ok(text.to_owned())
}

/// Validates a bot's short position tag shown beside its name (1–40 chars, single line).
pub fn validate_team_role(value: &str) -> Result<String> {
    let text = value.trim();
    if text.is_empty() || text.chars().count() > 40 || text.contains(['\n', '\r']) {
        return Err(AppError::Validation(
            "team_role must be one line of 1-40 characters naming the bot's position (e.g. \"Media Lead\" or \"Trưởng nhóm Media\")"
                .to_owned(),
        ));
    }
    Ok(text.to_owned())
}

/// Validates a bot's one-line scope description (<= 160 chars, single line).
pub fn validate_description(value: &str) -> Result<String> {
    let text = value.trim();
    if text.chars().count() > 160 || text.contains(['\n', '\r']) {
        return Err(AppError::Validation(
            "description must be a single line of 160 characters or fewer".to_owned(),
        ));
    }
    Ok(text.to_owned())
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
            "agent {name:?} already has the temperament {existing:?}, which never changes. Adjust the bot’s role through its rules or create a different bot"
        ))),
        _ => Ok(asked),
    }
}

/// Normalize an operator-supplied name into a kebab-case address. Canonical UUIDs pass through unchanged.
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

/// All bots can work with local files and structured data.
pub fn teammate_is_data_capable(_template: &crate::agent_manager::AgentTemplate) -> bool {
    true
}
