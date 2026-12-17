use crate::models::{AgentSummary, PersistAgentRequest};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotFormValues {
    /// The name people see; a unique mention slug is derived from it.
    pub name: String,
    pub avatar: Option<crate::models::agents::BotAvatarSpec>,
}

/// Validates bot form fields before submitting `POST /api/agents`.
pub fn validate_bot_form(
    values: &BotFormValues,
    existing_agents: &[AgentSummary],
) -> Result<(), String> {
    let name = values.name.trim();
    if name.is_empty() {
        return Err("Name the bot.".to_owned());
    }
    if existing_agents
        .iter()
        .any(|a| a.name.trim().eq_ignore_ascii_case(name))
    {
        return Err(format!("A bot named {name} already exists."));
    }
    Ok(())
}

/// Derives the server-compatible slug for a bot name.
fn slugify_bot_id(name: &str) -> String {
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

/// A unique mention slug for a new bot; `main` is reserved. `None` when the name has
/// no ASCII letters or digits, so the server can pick a slug.
pub fn new_bot_id(name: &str, existing_agents: &[AgentSummary]) -> Option<String> {
    let slug = slugify_bot_id(name);
    if slug.is_empty() {
        return None;
    }
    let taken = |id: &str| id == "main" || existing_agents.iter().any(|a| a.mention_slug() == id);
    if !taken(&slug) {
        return Some(slug);
    }
    (2..)
        .map(|n| format!("{slug}-{n}"))
        .find(|candidate| !taken(candidate))
}

/// Converts validated `BotFormValues` into a `PersistAgentRequest` matching server semantics.
pub fn build_persist_request(
    values: &BotFormValues,
    existing_agents: &[AgentSummary],
) -> PersistAgentRequest {
    let name = values.name.trim();
    PersistAgentRequest {
        name: new_bot_id(name, existing_agents).unwrap_or_else(|| name.to_owned()),
        display_name: Some(name.to_owned()),
        avatar: values.avatar.clone(),
        system_prompt: String::new(),
        data_capable: false,
        // A new bot starts on the connected provider's default; the bot panel's model picker
        // changes it.
        model: None,
        effort: None,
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
            slug: String::new(),
            is_main: false,
            name: name.to_owned(),
            emoji: String::new(),
            workspace: String::new(),
            description: String::new(),
            system_prompt: String::new(),
            rules: None,
            inbox_enabled: false,
            data_capable: false,
            claim_tags: None,
            temperament: None,
            color: None,
            avatar: None,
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
            activity: None,
            current_step: None,
            pending_inbox_count: 0,
            pending_approval_count: 0,
            last_completed_at: None,
            last_outcome_at: None,
            last_direct_message: None,
        }
    }

    #[test]
    fn validate_bot_form_needs_a_name_no_other_bot_uses() {
        let existing = vec![
            sample_agent("main", "Dino"),
            sample_agent("reviewer", "Reviewer"),
        ];
        let named = |name: &str| BotFormValues {
            name: name.into(),
            ..Default::default()
        };

        assert!(validate_bot_form(&named("   "), &existing).is_err());
        assert!(validate_bot_form(&named("dino"), &existing).is_err());
        assert!(validate_bot_form(&named(" reviewer "), &existing).is_err());
        // Ids never show: "Main" is free while the Main bot is named Dino.
        assert!(validate_bot_form(&named("Main"), &existing).is_ok());
        assert!(validate_bot_form(&named("QA Reviewer"), &existing).is_ok());
        assert!(validate_bot_form(&named("Linh Nguyễn"), &existing).is_ok());
    }

    #[test]
    fn new_bot_id_numbers_past_taken_ids() {
        let existing = vec![
            sample_agent("main", "Dino"),
            sample_agent("qa", "Quality"),
            sample_agent("qa-2", "Quality 2"),
        ];
        assert_eq!(
            new_bot_id("QA Reviewer", &existing).as_deref(),
            Some("qa-reviewer")
        );
        assert_eq!(new_bot_id("QA", &existing).as_deref(), Some("qa-3"));
        assert_eq!(new_bot_id("main", &existing).as_deref(), Some("main-2"));
        assert_eq!(new_bot_id("Trợ lý", &existing).as_deref(), Some("tr-l"));
        assert_eq!(new_bot_id("助手", &existing), None);
    }

    #[test]
    fn build_persist_request_uses_the_name_for_id_and_display() {
        let req = build_persist_request(
            &BotFormValues {
                name: " QA Reviewer ".into(),
                avatar: Some(crate::models::agents::BotAvatarSpec {
                    shape: "circle".into(),
                    expression: "happy".into(),
                    color: "blue".into(),
                }),
            },
            &[],
        );
        assert!(req.create);
        assert_eq!(req.name, "qa-reviewer");
        assert_eq!(req.display_name.as_deref(), Some("QA Reviewer"));
        assert_eq!(req.avatar.as_ref().unwrap().shape, "circle");
        assert_eq!(req.avatar.as_ref().unwrap().color, "blue");
        let body = serde_json::to_value(&req).unwrap();
        assert_eq!(
            body["avatar"],
            serde_json::json!({"shape": "circle", "expression": "happy", "color": "blue"})
        );
        assert!(req.system_prompt.is_empty());
        assert_eq!(req.model, None);

        let unicode = build_persist_request(
            &BotFormValues {
                name: "助手".into(),
                ..Default::default()
            },
            &[],
        );
        assert_eq!(unicode.name, "助手");
        assert_eq!(unicode.display_name.as_deref(), Some("助手"));
        assert_eq!(unicode.description, None);
        assert!(unicode.avatar.is_none());
        assert!(
            serde_json::to_value(unicode)
                .unwrap()
                .get("avatar")
                .is_none()
        );
    }
}
