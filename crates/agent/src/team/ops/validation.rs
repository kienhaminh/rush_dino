use rushdino_common::{bot_identity, AppError, Result};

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
    let Some(list) = configured_skills.filter(|list| !list.is_empty()) else {
        return Ok(());
    };
    let mut seen = std::collections::HashSet::new();
    for name in list.split(',').map(str::trim) {
        if name.is_empty() || !seen.insert(name) {
            return Err(AppError::Validation(
                "each skill must have a unique, non-empty name".into(),
            ));
        }
        if skills.is_disabled(name) || skills.load(name).is_err() {
            return Err(AppError::Validation(format!(
                "skill is unavailable: {name}. Use an exact installed name from skills action search or omit skills and describe the work in system_prompt."
            )));
        }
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

/// Validates a bot's short personal display name (1–40 chars, single line, no role separator).
pub fn validate_display_name(value: &str) -> Result<String> {
    let text = value.trim();
    if !bot_identity::valid_display_name(text) {
        return Err(AppError::Validation(
            "display_name must be a personal name alone on one line (1–40 characters, e.g. Minh). Put the title in team_role and duties in system_prompt."
                .to_owned(),
        ));
    }
    Ok(text.to_owned())
}

/// Validates a bot's short position tag shown beside its name (1–40 chars, single line).
pub fn validate_team_role(value: &str) -> Result<String> {
    let text = value.trim();
    if !bot_identity::valid_team_role(text) {
        return Err(AppError::Validation(
            "team_role must be a job title alone on one line (1–40 characters, e.g. Trưởng nhóm Media). Put the name in display_name and duties in system_prompt."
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
            "agent {name:?} already has the temperament {existing:?}, which never changes. Adjust the bot’s duties in system_prompt or create a different bot"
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
