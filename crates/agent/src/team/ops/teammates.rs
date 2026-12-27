use rushdino_common::{AppError, Result};
use uuid::Uuid;

use crate::{
    agent_manager::{
        default_avatar_for_roster, validate_avatar, AgentManager, AgentTemplate, MAIN_BOT_SLUG,
    },
    runtime_context::ToolExecutionContext,
    skill_manager::SkillManager,
};

use super::{
    bot_access::{authorize_existing, authorize_peer_creation, require_other_peer, Change},
    ensure_main_operator_turn, is_peer_operator_turn,
    validation::{
        assign_temperament, default_temperament, normalize_agent_name, validate_capabilities,
        validate_description, validate_display_name, validate_effort, validate_model_tier,
        validate_team_role,
    },
    PersistTeammateInput,
};

/// Optional live capability and provider context used when an in-process agent tool creates or
/// updates a bot definition.
#[derive(Default)]
pub struct BotCapabilityContext<'a> {
    pub skill_manager: Option<&'a SkillManager>,
    pub provider: Option<&'a rushdino_providers::Provider>,
}

/// Create a new teammate without replacing an existing bot.
pub async fn create_agent_for_caller(
    ctx: &ToolExecutionContext,
    manager: &AgentManager,
    caps: BotCapabilityContext<'_>,
    mut input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    let peer = is_peer_operator_turn(ctx);
    if !peer {
        ensure_main_operator_turn(ctx)?;
    }
    input.create = true;
    let slug = normalize_agent_name(input.name.trim());
    if slug == MAIN_BOT_SLUG {
        return Err(AppError::Conflict(
            "a bot with id \"main\" already exists".to_owned(),
        ));
    }
    if let Some(skills) = caps.skill_manager {
        validate_capabilities(skills, input.skills.as_deref())?;
    }
    if peer {
        authorize_peer_creation(ctx, &input).await?;
    }
    persist_teammate_async(manager, input).await
}

/// A peer may update another peer after an isolated check of the requested fields.
pub async fn update_agent_for_caller(
    ctx: &ToolExecutionContext,
    manager: &AgentManager,
    caps: BotCapabilityContext<'_>,
    mut input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    let peer = is_peer_operator_turn(ctx);
    let id = normalize_agent_name(&input.name);
    if peer {
        require_other_peer(ctx, &id)?;
    } else {
        ensure_main_operator_turn(ctx)?;
    }
    if id.is_empty() {
        return Err(AppError::Validation("agent_id is required".to_owned()));
    }
    let existing = manager
        .get(&id)
        .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    if peer && (existing.is_main || existing.id == ctx.actor_id) {
        return Err(AppError::forbidden(
            "protected_bot",
            "Main and the acting bot are protected",
        ));
    }
    if peer && id != input.name {
        return Err(AppError::Validation(
            "Use the exact bot ID from manage_bots list.".into(),
        ));
    }
    input.name = existing.id.clone();
    input.create = false;
    if let Some(skills) = caps.skill_manager {
        let skills_list = input.skills.as_deref().or(existing.skills.as_deref());
        validate_capabilities(skills, skills_list)?;
    }
    if peer {
        let roster = authorize_existing(ctx, manager, Change::Update(&input)).await?;
        let template = build_teammate_template(manager, input)?;
        manager.save_reviewed_update(&template, &roster).await?;
        Ok(template)
    } else {
        persist_teammate_async(manager, input).await
    }
}

/// Create a brand-new teammate on disk, refusing duplicates with `409 Conflict`.
pub fn create_agent(
    manager: &AgentManager,
    mut input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    input.create = true;
    persist_teammate(manager, input)
}

fn build_teammate_template(
    manager: &AgentManager,
    input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    for (field, value) in [
        ("skills", &input.skills),
        ("icon", &input.icon),
        ("color", &input.color),
        ("temperament", &input.temperament),
        ("profile_id", &input.profile_id),
        ("model", &input.model),
        ("model_tier", &input.model_tier),
        ("effort", &input.effort),
    ] {
        if value
            .as_ref()
            .is_some_and(|value| value.contains(['\n', '\r']))
        {
            return Err(AppError::Validation(format!(
                "{field} must be a single-line string"
            )));
        }
    }
    let raw_name = input.name.trim();
    if raw_name.is_empty() {
        return Err(AppError::Validation("bot name is required".to_owned()));
    }
    let slug = normalize_agent_name(raw_name);
    let selector = if slug.is_empty() {
        let suffix = Uuid::new_v4().simple().to_string();
        format!("bot-{}", &suffix[..8])
    } else {
        slug
    };

    let existing = manager.get(&selector);
    if existing.is_none() && Uuid::try_parse(&selector).is_ok() {
        return Err(AppError::NotFound(format!("unknown bot UUID: {selector}")));
    }
    if selector == "desktop" {
        return Err(AppError::Validation("reserved bot slug".into()));
    }
    let is_main = existing.as_ref().is_some_and(|bot| bot.is_main);
    let id = existing
        .as_ref()
        .map_or_else(|| Uuid::new_v4().to_string(), |bot| bot.id.clone());
    let slug = existing.as_ref().map_or(selector, |bot| bot.slug.clone());
    let description = match input.description.as_deref() {
        Some(raw) => validate_description(raw)?,
        None => existing
            .as_ref()
            .map(|prev| prev.description.clone())
            .unwrap_or_default(),
    };
    if input.create && (is_main || existing.is_some()) {
        return Err(AppError::Conflict(format!(
            "a bot with id {id:?} already exists"
        )));
    }

    let display_name = match input.display_name.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(validate_display_name(trimmed)?)
            }
        }
        None => match &existing {
            Some(prev) => {
                if raw_name != prev.id && raw_name != prev.slug {
                    Some(raw_name.to_owned())
                } else {
                    prev.display_name.clone()
                }
            }
            None => Some(raw_name.to_owned()),
        },
    };
    if input.display_name.is_some() {
        if let Some(name) = display_name.as_deref() {
            let main = manager.get_main();
            let duplicate = std::iter::once(main)
                .chain(manager.list())
                .any(|other| other.id != id && other.label().eq_ignore_ascii_case(name));
            if duplicate {
                return Err(AppError::Conflict(format!(
                    "a bot named {name:?} already exists"
                )));
            }
        }
    }
    let team_role = match input.team_role.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(validate_team_role(trimmed)?)
            }
        }
        None => existing.as_ref().and_then(|t| t.team_role.clone()),
    };
    let system_prompt = match input.system_prompt.as_deref() {
        Some(text) => {
            crate::system_prompt::personality_body(&slug, display_name.as_deref(), text).to_owned()
        }
        None => existing
            .as_ref()
            .map(|bot| bot.system_prompt.clone())
            .unwrap_or_default(),
    };

    let model_tier = match input.model_tier.as_deref() {
        Some(raw) => Some(validate_model_tier(raw)?),
        None => existing
            .as_ref()
            .and_then(|teammate| teammate.model_tier.clone()),
    };
    let model = match input.model.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.chars().count() > 120 {
                return Err(AppError::Validation(
                    "model must be 120 characters or fewer".to_owned(),
                ));
            }
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        None => existing.as_ref().and_then(|prev| prev.model.clone()),
    };
    let profile_id = match input.profile_id.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.chars().count() > 120 {
                return Err(AppError::Validation(
                    "profile_id must be 120 characters or fewer".to_owned(),
                ));
            }
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        None => {
            if input.model.as_deref().is_some_and(|m| m.trim().is_empty()) {
                None
            } else {
                existing.as_ref().and_then(|t| t.profile_id.clone())
            }
        }
    };
    let effort = match input.effort.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
                None
            } else {
                Some(validate_effort(trimmed)?)
            }
        }
        None => existing.as_ref().and_then(|t| t.effort.clone()),
    };
    let current = existing
        .as_ref()
        .and_then(|teammate| teammate.temperament.as_deref());
    let temperament = if is_main {
        match input.temperament.as_deref() {
            Some(asked) => Some(assign_temperament(&slug, current, asked)?),
            None => current.map(str::to_owned),
        }
    } else {
        match input.temperament.as_deref() {
            Some(asked) => Some(assign_temperament(&slug, current, asked)?),
            None => match (&existing, current) {
                (_, Some(kept)) => Some(kept.to_owned()),
                (None, None) => Some(default_temperament(&id).to_owned()),
                (Some(_), None) => None,
            },
        }
    };

    let clearable = |incoming: &Option<String>, fallback: Option<String>| -> Option<String> {
        match incoming.as_deref() {
            Some(raw) => {
                let trimmed = raw.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            }
            None => fallback,
        }
    };
    let rules = clearable(
        &input.rules,
        existing.as_ref().and_then(|t| t.rules.clone()),
    );
    let color = clearable(
        &input.color,
        existing.as_ref().and_then(|t| t.color.clone()),
    );
    let avatar = match input.avatar.as_ref() {
        Some(spec) => Some(validate_avatar(spec)?),
        None if existing.is_none() && !is_main => {
            let others = manager.list();
            let main = manager.get_main();
            let roster: Vec<_> = others
                .iter()
                .chain(std::iter::once(&main))
                .map(|t| (t.id.as_str(), t.avatar.as_ref()))
                .collect();
            Some(default_avatar_for_roster(&id, &roster))
        }
        None => existing.as_ref().and_then(|t| t.avatar.clone()),
    };

    Ok(AgentTemplate {
        id,
        slug,
        is_main,
        display_name,
        team_role,
        description,
        system_prompt,
        rules,
        icon: input
            .icon
            .or_else(|| existing.as_ref().and_then(|t| t.icon.clone())),
        skills: input
            .skills
            .or_else(|| existing.as_ref().and_then(|t| t.skills.clone())),
        color,
        avatar,
        profile_id,
        model,
        model_tier,
        effort,
        inbox_enabled: input
            .inbox_enabled
            .unwrap_or_else(|| existing.as_ref().map(|t| t.inbox_enabled).unwrap_or(true)),
        temperament,
    })
}

/// Persist (create or update) a bot in SQLite (`bots` table) and reload it.
pub async fn persist_teammate_async(
    manager: &AgentManager,
    input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    let slug = normalize_agent_name(input.name.trim());
    let create = input.create || slug.is_empty() || manager.get(&slug).is_none();
    let auto_avatar = create && input.avatar.is_none();
    let template = build_teammate_template(manager, input)?;
    let id = template.id.clone();
    manager
        .save_bot_inner(&template, auto_avatar, create)
        .await?;
    manager
        .get(&id)
        .ok_or_else(|| AppError::Agent(format!("failed to reload persisted bot {id}")))
}

/// Persist (create or update) a bot into the manager's in-memory store (sync unit tests).
pub fn persist_teammate(
    manager: &AgentManager,
    input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    let template = build_teammate_template(manager, input)?;
    let id = template.id.clone();
    manager.save(&template)?;
    manager
        .get(&id)
        .ok_or_else(|| AppError::Agent(format!("failed to reload persisted bot {id}")))
}

/// List teammates from the same store the HTTP collection uses.
pub fn list_teammates(manager: &AgentManager) -> Vec<AgentTemplate> {
    manager.list()
}
