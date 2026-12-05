use crate::models::{AgentSummary, PersistAgentRequest};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotFormValues {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub model: String,
    pub system_prompt: String,
    pub space_id: String,
}

/// Validates bot form fields before submitting `POST /api/agents`.
pub fn validate_bot_form(values: &BotFormValues, existing_agents: &[AgentSummary]) -> Result<(), String> {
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
pub fn build_persist_request(values: &BotFormValues) -> PersistAgentRequest {
    let raw_name = values.name.trim();
    let display_trimmed = values.display_name.trim();
    let opt_field = |raw: &str| -> Option<String> {
        let trimmed = raw.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let space_id = opt_field(&values.space_id);
    let space_lead = space_id.as_ref().map(|_| false);

    PersistAgentRequest {
        name: raw_name.to_owned(),
        display_name: opt_field(display_trimmed).or_else(|| opt_field(raw_name)),
        description: opt_field(&values.description),
        system_prompt: values.system_prompt.trim().to_owned(),
        data_capable: false,
        model: opt_field(&values.model),
        effort: None,
        space_id,
        space_lead,
        create: true,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AgentMood;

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
            color: None,
            avatar: None,
            space_owner: None,
            space_id: None,
            space_lead: false,
            team_role: None,
            reports_to: None,
            autopull_paused: false,
            model_tier: None,
            profile_id: None,
            model: None,
            effort: None,
            resolved_model: None,
            model_source: None,
            mood: AgentMood::Idle,
            active_task: None,
            current_step: None,
            pending_inbox_count: 0,
            pending_approval_count: 0,
            last_completed_at: None,
            last_outcome_at: None,
        }
    }

    #[test]
    fn validate_bot_form_rejects_empty_reserved_and_duplicate() {
        let existing = vec![
            sample_agent("main", "Main"),
            sample_agent("reviewer", "Reviewer"),
        ];

        assert!(validate_bot_form(&BotFormValues { name: "   ".into(), ..Default::default() }, &existing).is_err());
        assert!(validate_bot_form(&BotFormValues { name: "Main".into(), ..Default::default() }, &existing).is_err());
        assert!(validate_bot_form(&BotFormValues { name: "Reviewer".into(), ..Default::default() }, &existing).is_err());

        let valid = BotFormValues {
            name: "Planner".to_owned(),
            display_name: "Lead Planner".to_owned(),
            space_id: "build".to_owned(),
            ..Default::default()
        };
        assert!(validate_bot_form(&valid, &existing).is_ok());
    }

    #[test]
    fn build_persist_request_populates_create_fields() {
        let req = build_persist_request(&BotFormValues {
            name: "helper".into(),
            display_name: String::new(),
            description: "Assists".into(),
            model: " ".into(),
            system_prompt: "Be helpful.".into(),
            space_id: "build".into(),
        });
        assert!(req.create);
        assert_eq!(req.name, "helper");
        assert_eq!(req.display_name.as_deref(), Some("helper"));
        assert_eq!(req.description.as_deref(), Some("Assists"));
        assert_eq!(req.model, None);
        assert_eq!(req.space_id.as_deref(), Some("build"));
        assert_eq!(req.space_lead, Some(false));
    }
}
