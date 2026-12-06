use rushdino_common::{error::RefusalKind, AppError, Result};
use uuid::Uuid;

use crate::{
    agent_manager::{
        default_avatar_for_new_bot, shown_avatar_color, validate_avatar, AgentManager,
        AgentTemplate, MAIN_BOT_ID,
    },
    caller::Caller,
    runtime_context::ToolExecutionContext,
    skill_manager::SkillManager,
    tool_registry::ToolRegistry,
};

use super::{
    validation::{
        assign_temperament, default_temperament, normalize_agent_name, resolve_configured_tools,
        validate_capabilities, validate_effort, validate_model_tier,
    },
    PersistTeammateInput,
};

/// Optional live capability and provider context used when an in-process agent tool creates or
/// updates a bot definition.
#[derive(Default)]
pub struct BotCapabilityContext<'a> {
    pub tool_registry: Option<&'a ToolRegistry>,
    pub skill_manager: Option<&'a SkillManager>,
    pub provider: Option<&'a rushdino_providers::Provider>,
}

/// Ensures the caller is Main (`Turn::Main` at delegation depth 0) outside any external channel.
pub fn ensure_main_operator_turn(ctx: &ToolExecutionContext) -> Result<()> {
    ensure_main_operator_turn_to(ctx, "create or update bots")
}

/// [`ensure_main_operator_turn`] for another operator-only action, named in the refusal.
pub fn ensure_main_operator_turn_to(ctx: &ToolExecutionContext, action: &str) -> Result<()> {
    let is_main = Caller::from_context(ctx)
        .as_ref()
        .is_some_and(Caller::is_main);
    if !is_main || crate::channel_turn::channel_of_context(ctx).is_some() {
        return Err(AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: "main_operator_turn_required",
            message: format!("only Main in an operator conversation may {action}"),
        });
    }
    Ok(())
}

/// Creates a new peer bot for Main in an operator conversation, preserving Space boundaries and
/// validating requested capabilities.
pub async fn create_agent_for_caller(
    ctx: &ToolExecutionContext,
    manager: &AgentManager,
    caps: BotCapabilityContext<'_>,
    mut input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    ensure_main_operator_turn(ctx)?;
    input.create = true;
    input.space_id = None;
    input.space_lead = None;
    let slug = normalize_agent_name(input.name.trim());
    if slug == MAIN_BOT_ID {
        return Err(AppError::Conflict(
            "a bot with id \"main\" already exists".to_owned(),
        ));
    }
    if let (Some(registry), Some(skills)) = (caps.tool_registry, caps.skill_manager) {
        validate_capabilities(
            registry,
            skills,
            input.tools.as_deref(),
            input.skills.as_deref(),
        )?;
    }
    let unset = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
    if unset(&input.model) && unset(&input.model_tier) {
        if let Some(provider) = caps.provider {
            input.model = Some(crate::model_choice::default_bot_model(provider).to_owned());
        }
    }
    persist_teammate_async(manager, input).await
}

/// Updates an existing bot for Main in an operator conversation, preserving omitted fields and
/// existing Space assignment (`space_id`, `is_space_lead`).
pub async fn update_agent_for_caller(
    ctx: &ToolExecutionContext,
    manager: &AgentManager,
    caps: BotCapabilityContext<'_>,
    mut input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    ensure_main_operator_turn(ctx)?;
    let id = normalize_agent_name(&input.name);
    if id.is_empty() {
        return Err(AppError::Validation("agent_id is required".to_owned()));
    }
    let existing = manager
        .get(&id)
        .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    input.name = id;
    input.create = false;
    input.space_id = None;
    input.space_lead = None;
    if let (Some(registry), Some(skills)) = (caps.tool_registry, caps.skill_manager) {
        let tools = resolve_configured_tools(input.tools.as_deref(), existing.tools.as_deref());
        let skills_list = input.skills.as_deref().or(existing.skills.as_deref());
        validate_capabilities(registry, skills, tools.as_deref(), skills_list)?;
    }
    persist_teammate_async(manager, input).await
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
        ("tools", &input.tools),
        ("skills", &input.skills),
        ("icon", &input.icon),
        ("color", &input.color),
        ("claim_tags", &input.claim_tags),
        ("temperament", &input.temperament),
        ("profile_id", &input.profile_id),
        ("model", &input.model),
        ("model_tier", &input.model_tier),
        ("effort", &input.effort),
        ("space_id", &input.space_id),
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
    let name = if slug.is_empty() {
        let suffix = Uuid::new_v4().simple().to_string();
        format!("bot-{}", &suffix[..8])
    } else {
        slug
    };

    let is_main = name == crate::agent_manager::MAIN_BOT_ID;
    let existing = if is_main {
        Some(manager.get_main())
    } else {
        manager.get(&name)
    };
    let description = match input.description.as_deref() {
        Some(raw) => raw.trim().to_owned(),
        None => existing
            .as_ref()
            .map(|prev| prev.description.clone())
            .unwrap_or_default(),
    };
    if let Some(owner) = existing.as_ref().and_then(|t| t.space_owner.as_deref()) {
        return Err(AppError::Refused {
            kind: rushdino_common::error::RefusalKind::Conflict,
            code: "space_owned",
            message: format!(
                "bot `{name}` is owned by space `{owner}` and cannot be overwritten"
            ),
        });
    }
    if input.create && (is_main || existing.is_some()) {
        return Err(AppError::Conflict(format!(
            "a bot with id {name:?} already exists"
        )));
    }

    let display_name = match input.display_name.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        None => match &existing {
            Some(prev) => {
                if raw_name != prev.name {
                    Some(raw_name.to_owned())
                } else {
                    prev.display_name.clone()
                }
            }
            None => Some(raw_name.to_owned()),
        },
    };
    let effective_label = display_name.as_deref().unwrap_or(&name);

    let system_prompt = if input.system_prompt.trim().is_empty() {
        existing
            .as_ref()
            .map(|teammate| teammate.system_prompt.clone())
            .filter(|prompt| !prompt.is_empty())
            .unwrap_or_else(|| {
                if description.is_empty() {
                    format!("You are {effective_label}, an autonomous peer bot.")
                } else {
                    format!("You are {effective_label}, an autonomous peer bot. {description}")
                }
            })
    } else {
        input.system_prompt.trim().to_owned()
    };

    let tools = resolve_configured_tools(
        input.tools.as_deref(),
        existing.as_ref().and_then(|teammate| teammate.tools.as_deref()),
    );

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
        None => match &existing {
            Some(prev) => prev.model.clone(),
            None if !is_main && model_tier.is_none() => {
                Some(rushdino_providers::catalog::DEFAULT_MAIN_MODEL.to_owned())
            }
            None => None,
        },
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
            Some(asked) => Some(assign_temperament(&name, current, asked)?),
            None => current.map(str::to_owned),
        }
    } else {
        match input.temperament.as_deref() {
            Some(asked) => Some(assign_temperament(&name, current, asked)?),
            None => match (&existing, current) {
                (_, Some(kept)) => Some(kept.to_owned()),
                (None, None) => Some(default_temperament(&name).to_owned()),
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
    let rules = clearable(&input.rules, existing.as_ref().and_then(|t| t.rules.clone()));
    let color = clearable(&input.color, existing.as_ref().and_then(|t| t.color.clone()));
    let space_id = clearable(
        &input.space_id,
        existing.as_ref().and_then(|t| t.space_id.clone()),
    );
    let space_lead = if space_id.is_some() {
        input
            .space_lead
            .unwrap_or_else(|| existing.as_ref().map(|t| t.space_lead).unwrap_or(false))
    } else {
        false
    };
    let avatar = match input.avatar.as_ref() {
        Some(spec) => Some(validate_avatar(spec)?),
        None if existing.is_none() && !is_main => {
            let others = manager.list();
            let mut taken: Vec<&str> = others
                .iter()
                .filter(|t| t.name != name)
                .map(|t| shown_avatar_color(&t.name, t.avatar.as_ref()))
                .collect();
            taken.push(shown_avatar_color(MAIN_BOT_ID, manager.get_main().avatar.as_ref()));
            Some(default_avatar_for_new_bot(&name, &taken))
        }
        None => existing.as_ref().and_then(|t| t.avatar.clone()),
    };

    Ok(AgentTemplate {
        name,
        display_name,
        description,
        system_prompt,
        rules,
        icon: input
            .icon
            .or_else(|| existing.as_ref().and_then(|t| t.icon.clone())),
        tools,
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
        claim_tags: input
            .claim_tags
            .or_else(|| existing.as_ref().and_then(|t| t.claim_tags.clone())),
        temperament,
        space_owner: None,
        space_id,
        space_lead,
    })
}

/// Persist (create or update) a bot in SQLite (`bots` table) and reload it.
pub async fn persist_teammate_async(
    manager: &AgentManager,
    input: PersistTeammateInput,
) -> Result<AgentTemplate> {
    let template = build_teammate_template(manager, input)?;
    let id = template.name.clone();
    manager.save_bot(&template).await?;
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
    let id = template.name.clone();
    manager.save(&template)?;
    manager
        .get(&id)
        .ok_or_else(|| AppError::Agent(format!("failed to reload persisted bot {id}")))
}

/// List teammates from the same store the HTTP collection uses.
pub fn list_teammates(manager: &AgentManager) -> Vec<AgentTemplate> {
    manager.list()
}
