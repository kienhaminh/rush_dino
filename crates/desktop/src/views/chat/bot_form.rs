use crate::models::{AgentSummary, PersistAgentRequest};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotFormValues {
    /// The name people see; a unique mention slug is derived from it.
    pub name: String,
    pub team_role: String,
    pub avatar: Option<crate::models::agents::BotAvatarSpec>,
}

#[derive(Debug)]
pub(crate) enum BotFormError {
    Name(String),
    JobTitle(&'static str),
    Save(String),
}

/// Desktop is built separately. Match the shared name and job title rules on the server.
fn validate_label(text: &str, combined_error: &'static str) -> Result<(), &'static str> {
    if text.chars().count() > 40 || text.contains(char::is_control) {
        return Err("Use one line of up to 40 characters.");
    }
    if text.contains(|ch: char| ch.is_whitespace() && ch != ' ') {
        return Err("Use regular spaces between words.");
    }
    if text.contains(['–', '—', '·', '|', ':'])
        || text
            .split_whitespace()
            .any(|word| word.starts_with('-') || word.ends_with('-'))
    {
        return Err(combined_error);
    }
    Ok(())
}

/// Match the server's display-name check in both New Bot and the inline name editor.
pub(super) fn validate_bot_name(value: &str) -> Result<&str, &'static str> {
    let name = value.trim();
    if name.is_empty() {
        return Err("Enter a name.");
    }
    validate_label(name, "Enter a personal name without a role.")?;
    Ok(name)
}

/// Validates bot form fields before submitting `POST /api/bots`.
pub fn validate_bot_form(
    values: &BotFormValues,
    existing_agents: &[AgentSummary],
) -> Result<(), BotFormError> {
    let name = validate_bot_name(&values.name).map_err(|err| BotFormError::Name(err.into()))?;
    let folded = name.to_lowercase();
    if existing_agents
        .iter()
        .any(|a| a.name.trim().to_lowercase() == folded)
    {
        return Err(BotFormError::Name(format!(
            "A bot named {name} already exists."
        )));
    }
    let role = values.team_role.trim();
    if !role.is_empty() {
        validate_label(role, "Enter the job title without the name.")
            .map_err(BotFormError::JobTitle)?;
        if role.to_lowercase() == folded {
            return Err(BotFormError::JobTitle(
                "Use a job title different from the name.",
            ));
        }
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
    let role = values.team_role.trim();
    PersistAgentRequest {
        name: new_bot_id(name, existing_agents).unwrap_or_else(|| name.to_owned()),
        display_name: Some(name.to_owned()),
        team_role: (!role.is_empty()).then(|| role.to_owned()),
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
            inbox_enabled: false,
            data_capable: false,
            temperament: None,
            color: None,
            avatar: None,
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
            sample_agent("dung", "Dũng"),
        ];
        let named = |name: &str| BotFormValues {
            name: name.into(),
            ..Default::default()
        };

        assert!(validate_bot_form(&named("   "), &existing).is_err());
        assert!(validate_bot_form(&named("dino"), &existing).is_err());
        assert!(validate_bot_form(&named(" reviewer "), &existing).is_err());
        assert!(validate_bot_form(&named("DŨNG"), &existing).is_err());
        // Ids never show: "Main" is free while the Main bot is named Dino.
        assert!(validate_bot_form(&named("Main"), &existing).is_ok());
        assert!(validate_bot_form(&named("QA Reviewer"), &existing).is_ok());
        assert!(validate_bot_form(&named("Linh Nguyễn"), &existing).is_ok());
        assert!(validate_bot_form(&named("Minh – Trưởng nhóm Media"), &existing).is_err());
    }

    #[test]
    fn bot_name_keeps_personal_hyphens_but_rejects_roles_and_multiline_names() {
        for name in ["Jean-Luc", "Linh Nguyễn", "明", &"Đ".repeat(40)] {
            assert_eq!(validate_bot_name(name), Ok(name));
        }
        for name in [
            "Minh–Media",
            "Minh — Media",
            "Minh · Media",
            "Minh|Media",
            "Minh: Media",
            "Minh - Media",
            "Minh- Media",
            "Minh -Media",
            "-Minh",
            "Minh-",
            "Minh\nMedia",
            "Minh\tMedia",
            "Minh\u{a0}Media",
            "Minh\u{2028}Media",
            &"Đ".repeat(41),
        ] {
            assert!(validate_bot_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn bot_job_title_is_a_separate_optional_field() {
        let mut values = BotFormValues {
            name: " Minh ".into(),
            team_role: "  Trưởng nhóm Media  ".into(),
            ..Default::default()
        };
        assert!(validate_bot_form(&values, &[]).is_ok());
        let body = serde_json::to_value(build_persist_request(&values, &[])).unwrap();
        assert_eq!(body["name"], "minh");
        assert_eq!(body["displayName"], "Minh");
        assert_eq!(body["teamRole"], "Trưởng nhóm Media");
        assert!(body.get("description").is_none());
        assert_eq!(body["systemPrompt"], "");
        for role in ["", "   "] {
            values.team_role = role.into();
            assert!(validate_bot_form(&values, &[]).is_ok());
            let body = serde_json::to_value(build_persist_request(&values, &[])).unwrap();
            assert!(body.get("teamRole").is_none());
        }
        for role in [
            "MINH",
            "Minh – Media",
            "Media - Lead",
            "Media\u{a0}Lead",
            "Media\tLead",
            &"Đ".repeat(41),
        ] {
            values.team_role = role.into();
            assert!(
                matches!(
                    validate_bot_form(&values, &[]),
                    Err(BotFormError::JobTitle(_))
                ),
                "{role:?}"
            );
        }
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
                team_role: String::new(),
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
        assert!(body.get("rules").is_none());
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
