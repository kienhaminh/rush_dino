use std::cmp::Ordering;

use crate::models::{AgentMood, AgentOutcome, AgentSummary, PersistAgentRequest, SpaceView};

pub const EFFORT_OPTIONS: [(&str, &str); 9] = [
    ("", "Default"),
    ("off", "Off"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
    ("adaptive", "Adaptive"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceBadge {
    pub label: String,
    pub is_lead: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotStatusKind {
    Running,
    Waiting,
    Paused,
    Done,
    Failed,
    Idle,
}

impl BotStatusKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Working",
            Self::Waiting => "Awaiting approval",
            Self::Paused => "Paused",
            Self::Done => "Ready",
            Self::Failed => "Last run failed",
            Self::Idle => "Idle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFormValues {
    pub editing_id: Option<String>,
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub model: String,
    pub effort: String,
    pub system_prompt: String,
    pub space_id: String,
    pub is_space_lead: bool,
}

/// Returns agents sorted in a flat list: `main` first, then alphabetical by display name / id.
pub fn sort_agents(agents: &[AgentSummary]) -> Vec<&AgentSummary> {
    let mut sorted: Vec<&AgentSummary> = agents.iter().collect();
    sorted.sort_by(|a, b| match (a.id == "main", b.id == "main") {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a
            .name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id)),
    });
    sorted
}

/// Formats the compact `mono_font` model + effort metadata line for a team row.
pub fn format_bot_model_meta(agent: &AgentSummary) -> String {
    let model = agent
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            agent
                .resolved_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            agent
                .model_tier
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("default");

    let effort = agent
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match effort {
        Some(eff) => format!("{model} · {eff}"),
        None => model.to_owned(),
    }
}

/// Formats the subtle Space badge for an agent, if it belongs to a Space.
pub fn space_badge_for_agent(agent: &AgentSummary) -> Option<SpaceBadge> {
    let space = agent
        .space_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let label = if agent.space_lead {
        format!("Space Lead: {space}")
    } else {
        format!("Space: {space}")
    };
    Some(SpaceBadge {
        label,
        is_lead: agent.space_lead,
    })
}

/// Maps an `AgentSummary` into its semantic status kind for dot color and label pairing.
pub fn agent_status_kind(agent: &AgentSummary) -> BotStatusKind {
    if agent.health.is_paused() {
        return BotStatusKind::Paused;
    }
    if agent.pending_approval_count > 0
        || matches!(
            agent.mood,
            AgentMood::WaitingApproval | AgentMood::Blocked
        )
    {
        return BotStatusKind::Waiting;
    }
    if agent.activity.is_some()
        || agent.active_task.is_some()
        || matches!(
            agent.mood,
            AgentMood::Focused | AgentMood::Researching | AgentMood::Collaborating
        )
    {
        return BotStatusKind::Running;
    }
    match agent.last_outcome {
        Some(AgentOutcome::Failed) => BotStatusKind::Failed,
        Some(AgentOutcome::Success) => BotStatusKind::Done,
        None => BotStatusKind::Idle,
    }
}

/// Returns whether the bot can be deleted from TeamView (`main` and Space-owned bots cannot).
pub fn can_delete_agent(agent: &AgentSummary) -> bool {
    agent.id != "main" && agent.space_owner.is_none()
}

/// Builds `(value, label)` options for the optional `space_id` picker.
pub fn build_space_options(spaces: &[SpaceView], current_space_id: Option<&str>) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), "None".to_owned())];
    for space in spaces {
        options.push((space.id.clone(), display_space_label(&space.id)));
    }
    if let Some(current) = current_space_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !options.iter().any(|(id, _)| id == current)
    {
        options.push((current.to_owned(), display_space_label(current)));
    }
    options
}

pub fn display_space_label(id: &str) -> String {
    let mut chars = id.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Validates bot form fields before submitting `POST /api/agents`.
pub fn validate_bot_form(values: &BotFormValues, existing_agents: &[AgentSummary]) -> Result<(), String> {
    let is_editing = values.editing_id.is_some();
    if !is_editing {
        let trimmed_name = values.name.trim();
        if trimmed_name.is_empty() {
            return Err("Bot name is required.".to_owned());
        }
        let slug = slugify_bot_id(trimmed_name);
        if slug.is_empty() {
            return Err("Bot name must contain letters or numbers.".to_owned());
        }
        if slug == "main" {
            return Err("`main` is reserved for the Main bot.".to_owned());
        }
        if existing_agents.iter().any(|a| a.id == slug) {
            return Err(format!("A bot with id `{slug}` already exists."));
        }
    }

    if values.is_space_lead && values.space_id.trim().is_empty() {
        return Err("Select a Space before enabling Space Lead.".to_owned());
    }

    Ok(())
}

/// Derives the server-compatible slug preview for a new bot name.
pub fn slugify_bot_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Converts validated `BotFormValues` into a `PersistAgentRequest` matching server semantics.
pub fn build_persist_request(
    values: &BotFormValues,
    existing: Option<&AgentSummary>,
) -> PersistAgentRequest {
    let is_editing = values.editing_id.is_some();
    let is_main = values.editing_id.as_deref() == Some("main");
    let raw_name = values.name.trim();
    let display_trimmed = values.display_name.trim();
    let desc_trimmed = values.description.trim();
    let model_trimmed = values.model.trim();
    let effort_trimmed = values.effort.trim();
    let prompt_trimmed = values.system_prompt.trim();
    let space_trimmed = values.space_id.trim();

    let name = values
        .editing_id
        .clone()
        .unwrap_or_else(|| raw_name.to_owned());

    let display_name = if !display_trimmed.is_empty() {
        Some(display_trimmed.to_owned())
    } else if !is_editing && !raw_name.is_empty() {
        Some(raw_name.to_owned())
    } else {
        None
    };

    let opt_field = |raw: &str| -> Option<String> {
        (is_editing || !raw.is_empty()).then(|| raw.to_owned())
    };

    let description = opt_field(desc_trimmed);

    let model = if is_main {
        None
    } else {
        opt_field(model_trimmed)
    };

    let effort = opt_field(effort_trimmed);

    let space_id = if is_main {
        None
    } else {
        opt_field(space_trimmed)
    };

    let space_lead = if is_main {
        None
    } else {
        Some(!space_trimmed.is_empty() && values.is_space_lead)
    };

    PersistAgentRequest {
        name,
        display_name,
        description,
        system_prompt: prompt_trimmed.to_owned(),
        data_capable: existing.map(|a| a.data_capable).unwrap_or(false),
        model,
        effort,
        space_id,
        space_lead,
        create: !is_editing,
        ..Default::default()
    }
}

/// Returns the display label for a bot, falling back to its ID if `name` is blank.
pub fn display_bot_name(agent: &AgentSummary) -> &str {
    let trimmed = agent.name.trim();
    if trimmed.is_empty() {
        agent.id.as_str()
    } else {
        trimmed
    }
}

/// Computes uppercase initials (1-2 chars) for a bot avatar chip.
pub fn bot_initials(agent: &AgentSummary) -> String {
    let source = display_bot_name(agent);
    let words: Vec<&str> = source.split_whitespace().collect();
    if words.len() >= 2 {
        let mut out = String::new();
        if let Some(a) = words[0].chars().next() {
            out.push(a.to_ascii_uppercase());
        }
        if let Some(b) = words[1].chars().next() {
            out.push(b.to_ascii_uppercase());
        }
        if !out.is_empty() {
            return out;
        }
    }
    source
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect::<String>()
        .chars()
        .take(2)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ItemHealth;

    fn sample_agent(id: &str, name: &str) -> AgentSummary {
        AgentSummary {
            id: id.to_owned(),
            name: name.to_owned(),
            emoji: String::new(),
            workspace: String::new(),
            description: String::new(),
            system_prompt: String::new(),
            rules: None,
            tools: None,
            inbox_enabled: false,
            data_capable: false,
            claim_tags: None,
            temperament: None,
            owns: None,
            anti_jobs: None,
            oversight: None,
            proof_requirements: None,
            color: None,
            avatar: None,
            space_owner: None,
            space_id: None,
            space_lead: false,
            team_role: None,
            model_tier: None,
            profile_id: None,
            model: None,
            effort: None,
            resolved_model: None,
            model_source: None,
            mood: AgentMood::Idle,
            active_task: None,
            activity: None,
            pending_inbox_count: 0,
            pending_approval_count: 0,
            last_completed_at: None,
            last_outcome: None,
            last_outcome_at: None,
            health: ItemHealth::default(),
        }
    }

    #[test]
    fn space_badge_formats_lead_and_member() {
        let mut lead = sample_agent("build-lead", "Build Lead");
        lead.space_id = Some("build".to_owned());
        lead.space_lead = true;
        assert_eq!(
            space_badge_for_agent(&lead),
            Some(SpaceBadge {
                label: "Space Lead: build".to_owned(),
                is_lead: true,
            })
        );

        let mut member = sample_agent("builder", "Builder");
        member.space_id = Some("build".to_owned());
        member.space_lead = false;
        assert_eq!(
            space_badge_for_agent(&member),
            Some(SpaceBadge {
                label: "Space: build".to_owned(),
                is_lead: false,
            })
        );

        let plain = sample_agent("helper", "Helper");
        assert_eq!(space_badge_for_agent(&plain), None);
    }

    #[test]
    fn format_bot_model_meta_prefers_pinned_then_resolved_then_tier() {
        let mut bot = sample_agent("scout", "Scout");
        assert_eq!(format_bot_model_meta(&bot), "default");

        bot.model_tier = Some("balanced".to_owned());
        assert_eq!(format_bot_model_meta(&bot), "balanced");

        bot.resolved_model = Some("gpt-5.4".to_owned());
        assert_eq!(format_bot_model_meta(&bot), "gpt-5.4");

        bot.model = Some("claude-sonnet-4.5".to_owned());
        bot.effort = Some("high".to_owned());
        assert_eq!(format_bot_model_meta(&bot), "claude-sonnet-4.5 · high");
    }

    #[test]
    fn sort_agents_puts_main_first_then_alphabetical() {
        let a = sample_agent("zeta", "Zeta");
        let b = sample_agent("alpha", "Alpha");
        let m = sample_agent("main", "Main");
        let agents = vec![a, m, b];
        let ids: Vec<&str> = sort_agents(&agents).into_iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "alpha", "zeta"]);
    }

    #[test]
    fn validate_bot_form_rejects_empty_reserved_duplicate_and_orphan_lead() {
        let existing = vec![
            sample_agent("main", "Main"),
            sample_agent("reviewer", "Reviewer"),
        ];

        let empty = BotFormValues {
            editing_id: None,
            name: "   ".to_owned(),
            display_name: String::new(),
            description: String::new(),
            model: String::new(),
            effort: String::new(),
            system_prompt: String::new(),
            space_id: String::new(),
            is_space_lead: false,
        };
        assert!(validate_bot_form(&empty, &existing).is_err());

        let reserved = BotFormValues {
            name: "Main".to_owned(),
            ..empty.clone()
        };
        assert!(validate_bot_form(&reserved, &existing).is_err());

        let duplicate = BotFormValues {
            name: "Reviewer".to_owned(),
            ..empty.clone()
        };
        assert!(validate_bot_form(&duplicate, &existing).is_err());

        let orphan_lead = BotFormValues {
            name: "Planner".to_owned(),
            is_space_lead: true,
            ..empty.clone()
        };
        assert!(validate_bot_form(&orphan_lead, &existing).is_err());

        let valid = BotFormValues {
            name: "Planner".to_owned(),
            display_name: "Lead Planner".to_owned(),
            space_id: "build".to_owned(),
            is_space_lead: true,
            ..empty
        };
        assert!(validate_bot_form(&valid, &existing).is_ok());
    }

    #[test]
    fn main_and_space_owned_bots_cannot_be_deleted() {
        let main = sample_agent("main", "Main");
        assert!(!can_delete_agent(&main));

        let mut space_bot = sample_agent("build-lead", "Build Lead");
        space_bot.space_owner = Some("build".to_owned());
        assert!(!can_delete_agent(&space_bot));

        let custom = sample_agent("helper", "Helper");
        assert!(can_delete_agent(&custom));
    }

    #[test]
    fn build_persist_request_clears_space_when_editing() {
        let existing = sample_agent("helper", "Helper");
        let values = BotFormValues {
            editing_id: Some("helper".to_owned()),
            name: "helper".to_owned(),
            display_name: "Helper Pro".to_owned(),
            description: "Assists".to_owned(),
            model: String::new(),
            effort: "medium".to_owned(),
            system_prompt: "Be helpful.".to_owned(),
            space_id: String::new(),
            is_space_lead: true,
        };
        let req = build_persist_request(&values, Some(&existing));
        assert!(!req.create);
        assert_eq!(req.name, "helper");
        assert_eq!(req.display_name.as_deref(), Some("Helper Pro"));
        assert_eq!(req.space_id.as_deref(), Some(""));
        assert_eq!(req.space_lead, Some(false));
        assert_eq!(req.effort.as_deref(), Some("medium"));
    }
}
