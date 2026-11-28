//! Operator team operations: persist teammates, assign work, and hand off tasks.
//!
//! These functions are the shipped persist / assign / handoff path used by the
//! HTTP API, CLI, and desktop HQ. They do not call an LLM.

use rushdino_common::{models::Role, AppError, Result};
use uuid::Uuid;

use crate::{
    agent_manager::{validate_avatar, AgentManager, AgentTemplate, BotAvatarSpec, OversightLevel},
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
    conversation::ConversationManager,
    engine::bootstrap::title_from,
};

/// Inbox sender identity for work assigned by the human operator.
pub const OPERATOR_ID: &str = "operator";

/// Tools every new teammate gets: the shell for the `rushdino` CLI (its inbox included) and
/// `read`.
pub const DEFAULT_TEAM_TOOLS: &str = "bash, read";

/// File tools, used when the operator marks a teammate as data-capable and does not specify a
/// custom tool list.
pub const DEFAULT_DATA_TOOLS: &str = "read, write, edit, bash, glob, grep";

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

/// An oversight level is `hand_over`, `review`, or `approve`.
pub fn validate_oversight(value: &str) -> Result<OversightLevel> {
    OversightLevel::parse(value).ok_or_else(|| {
        AppError::Validation(
            "oversight must be hand_over (runs alone), review (drafts/checks first) or approve (stops before external/mutating actions)"
                .to_owned(),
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

/// Input for creating or updating a named bot in SQLite.
#[derive(Debug, Clone, Default)]
pub struct PersistTeammateInput {
    pub name: String,
    pub display_name: Option<String>,
    /// Omitted (`None`) preserves the existing bot's description on update or defaults to `""` on create.
    pub description: Option<String>,
    pub system_prompt: String,
    pub rules: Option<String>,
    pub icon: Option<String>,
    pub tools: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub avatar: Option<BotAvatarSpec>,
    pub inbox_enabled: Option<bool>,
    pub data_capable: bool,
    pub claim_tags: Option<String>,
    /// The personality to assign. Omitted on create, a stable default is assigned; omitted on
    /// update, the existing one is kept. A bot that has one can never be given another.
    pub temperament: Option<String>,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    /// The capability tier to use: fast, balanced or deep. Omitted, the existing tier is kept, and
    /// a new peer bot defaults to `gpt-6.2-sol` unless a tier or model is chosen.
    pub model_tier: Option<String>,
    pub effort: Option<String>,
    /// What this bot owns (deliverables and definition of done).
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`); defaults to `review` on create.
    pub oversight: Option<String>,
    /// Required proof of work before reporting completion.
    pub proof_requirements: Option<String>,
    /// Create only: fail instead of overwriting a bot with the same id.
    pub create: bool,
}

/// Work the operator (or another agent) wants a named teammate to take.
#[derive(Debug, Clone)]
pub struct AssignWorkInput {
    pub agent_id: String,
    pub message: String,
}

/// Persisted assignment attributable to a chosen teammate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignmentRecord {
    pub assignment_id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub conversation_id: String,
    pub from: String,
    pub to: String,
    pub message: String,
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

/// True when this teammate can work local files or structured data.
pub fn teammate_is_data_capable(template: &AgentTemplate) -> bool {
    template
        .tools
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .any(|tool| matches!(tool, "read" | "write" | "edit" | "bash" | "glob" | "grep"))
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
        ("oversight", &input.oversight),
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

    let tools = if is_main {
        input
            .tools
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| existing.as_ref().and_then(|t| t.tools.clone()))
    } else {
        match input.tools {
            Some(ref raw) if !raw.trim().is_empty() => Some(raw.trim().to_owned()),
            _ if input.data_capable => Some(DEFAULT_DATA_TOOLS.to_owned()),
            _ => existing
                .as_ref()
                .and_then(|teammate| teammate.tools.clone())
                .or_else(|| Some(DEFAULT_TEAM_TOOLS.to_owned())),
        }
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

    let oversight = match input.oversight.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(validate_oversight(raw)?),
        _ => existing
            .as_ref()
            .and_then(|teammate| teammate.oversight)
            .or_else(|| existing.is_none().then_some(OversightLevel::Review)),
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
    let owns = clearable(&input.owns, existing.as_ref().and_then(|t| t.owns.clone()));
    let anti_jobs = clearable(
        &input.anti_jobs,
        existing.as_ref().and_then(|t| t.anti_jobs.clone()),
    );
    let proof_requirements = clearable(
        &input.proof_requirements,
        existing
            .as_ref()
            .and_then(|t| t.proof_requirements.clone()),
    );
    let color = clearable(&input.color, existing.as_ref().and_then(|t| t.color.clone()));
    let avatar = match input.avatar.as_ref() {
        Some(spec) => Some(validate_avatar(spec)?),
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
        owns,
        anti_jobs,
        oversight,
        proof_requirements,
        space_owner: None,
        sandbox_policy: existing.as_ref().and_then(|t| t.sandbox_policy.clone()),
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

/// Assign work to a named teammate. Persists an operator→agent inbox message
/// and a user message on that agent's conversation. Does not call an LLM.
pub async fn assign_work(
    manager: &AgentManager,
    messages: &AgentMessageStore,
    conversations: &ConversationManager,
    input: AssignWorkInput,
    profile_id: &str,
    model: &str,
) -> Result<AssignmentRecord> {
    let agent_id = normalize_agent_name(&input.agent_id);
    let message = input.message.trim();
    if message.is_empty() {
        return Err(AppError::Validation(
            "assignment message is required".to_owned(),
        ));
    }

    if profile_id.trim().is_empty() || model.trim().is_empty() {
        return Err(AppError::Validation(
            "assignment provider profile and model are required".into(),
        ));
    }
    let teammate = manager
        .get(&agent_id)
        .ok_or_else(|| AppError::Validation(format!("unknown agent: {agent_id}")))?;
    // The tier is the teammate's setting; a teammate pinned to a profile and model runs on the
    // pin, and one with no tier runs in normal mode (docs/features/models.md).
    let assignment_tier = if crate::model_choice::has_pinned_model(&teammate) {
        None
    } else {
        teammate
            .model_tier
            .as_deref()
            .map(validate_model_tier)
            .transpose()?
    };

    let context = crate::runtime_context::current_tool_execution_context();
    let (
        sender,
        mission_id,
        root_chat_conversation_id,
        root_run_id,
        hop_count,
        permission_policy,
        permission_task,
        permission_verified,
        oversight_override,
    ) = if let Some(ctx) = &context {
        let sender = ctx.actor_id.trim().to_owned();
        if sender.is_empty() {
            return Err(AppError::Validation(
                "assignment caller identity is required".into(),
            ));
        }
        if sender == agent_id {
            return Err(AppError::Validation(
                "agent cannot assign work to itself".into(),
            ));
        }
        let next_hop = if ctx
            .conversation_id
            .as_deref()
            .is_some_and(crate::agent_message_store::is_inbox_conversation)
        {
            ctx.hop_count.saturating_add(1)
        } else {
            ctx.hop_count
        };
        let mission_id = ctx.mission_id.clone().or_else(|| ctx.run_id.clone());
        let mission_exceeded = if next_hop >= crate::team_inbox::MAX_MISSION_HOPS {
            true
        } else if let Some(ref mission) = mission_id {
            messages.mission_hop_count(mission).await?
                >= i64::from(crate::team_inbox::MAX_MISSION_HOPS) * 3
        } else {
            false
        };
        if mission_exceeded && agent_id != crate::agent_manager::MAIN_BOT_ID {
            return Err(AppError::Validation(format!(
                "assignment blocked to stop a runaway mission: exceeded maximum {} inter-agent hops",
                crate::team_inbox::MAX_MISSION_HOPS
            )));
        }
        if sender != crate::agent_manager::MAIN_BOT_ID
            && agent_id != crate::agent_manager::MAIN_BOT_ID
        {
            let since = (chrono::Utc::now() - chrono::Duration::minutes(10))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            if messages.pair_streak(&sender, &agent_id, &since).await? >= 4 {
                return Err(AppError::Validation(format!(
                    "assignment blocked to stop a loop: {sender} and {agent_id} already traded 4 consecutive messages"
                )));
            }
        }
        (
            sender,
            mission_id,
            ctx.root_chat
                .as_ref()
                .map(|r| r.conversation_id.clone())
                .or_else(|| ctx.conversation_id.clone()),
            ctx.root_run_id.clone().or_else(|| ctx.run_id.clone()),
            Some(next_hop),
            Some(ctx.permission_policy),
            ctx.permission_task.clone(),
            Some(ctx.permission_verified),
            (ctx.oversight == Some(OversightLevel::Approve)).then(|| "approve".to_owned()),
        )
    } else {
        (
            OPERATOR_ID.to_owned(),
            None,
            None,
            None,
            None,
            None,
            None,
            Some(true),
            None,
        )
    };

    let state = if teammate.inbox_enabled {
        AgentMessageState::Pending
    } else {
        AgentMessageState::Processed
    };
    let delivered = messages
        .send_structured(SendMessageOptions {
            from: sender.clone(),
            to: agent_id.clone(),
            content: message.to_owned(),
            state,
            assignment_tier,
            assignment_profile_id: Some(profile_id.to_owned()),
            // Normal mode: a teammate with its own model runs on it, else on the sender's model.
            assignment_model: Some(
                teammate
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|own| !own.is_empty())
                    .unwrap_or(model)
                    .to_owned(),
            ),
            mission_id,
            root_chat_conversation_id,
            root_run_id,
            hop_count,
            permission_policy,
            permission_task,
            permission_verified,
            oversight_override,
            ..Default::default()
        })
        .await?;

    let conversation_id = agent_id.clone();
    let title = format!("{agent_id}: {}", title_from(message));
    conversations
        .create_agent_conversation_with_id(&conversation_id, &title)
        .await?;
    conversations
        .save_message(
            &conversation_id,
            &rushdino_common::models::Message::new(Uuid::new_v4().to_string(), Role::User, message),
        )
        .await?;

    Ok(AssignmentRecord {
        assignment_id: delivered.id,
        agent_id: teammate.name.clone(),
        agent_name: teammate.name,
        conversation_id,
        from: sender,
        to: agent_id,
        message: message.to_owned(),
    })
}

#[cfg(test)]
#[path = "team_ops_tests.rs"]
mod tests;
