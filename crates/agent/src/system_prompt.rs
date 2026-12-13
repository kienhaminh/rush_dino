pub(crate) const MAIN_PERSONALITY: &str = "You are a concise, capable local-first AI assistant.";

/// Separate old generated introductions from the editable text, even after a rename.
/// Leave arbitrary role descriptions and mentions of names in the body intact.
pub(crate) fn personality_body<'a>(id: &str, display: Option<&str>, text: &'a str) -> &'a str {
    let text = text.trim();
    if id == "main" && text == "You are Dino, a concise, capable local-first AI assistant." {
        return MAIN_PERSONALITY;
    }
    if let Some(rest) = text.strip_prefix("You are ") {
        if let Some((label, body)) = rest.split_once(", an autonomous peer bot.") {
            if !label.contains(['\n', '\r'])
                && (body.is_empty() || body.starts_with(char::is_whitespace))
            {
                return body.trim_start();
            }
        }
        if let Some(body) = rest
            .strip_prefix(display.unwrap_or(id))
            .and_then(|s| s.strip_prefix('.'))
        {
            if body.is_empty() || body.starts_with(char::is_whitespace) {
                return body.trim_start();
            }
        }
    }
    text
}

pub(crate) fn bot_identity(id: &str, display: Option<&str>, text: &str) -> String {
    let display = display.map(str::trim).filter(|name| !name.is_empty());
    let label = display
        .map(str::to_owned)
        .unwrap_or_else(|| crate::humanize_agent_name(id));
    let body = personality_body(id, display, text);
    if body.is_empty() {
        format!("You are {label}.")
    } else {
        format!("You are {label}.\n\n{body}")
    }
}

/// Initial prompt. The harness supplies instructions when a turn starts.
pub fn bot_prompt(bot: &crate::AgentTemplate) -> String {
    let mut text = bot_identity(&bot.name, bot.display_name.as_deref(), &bot.system_prompt);
    if let Some(trait_name) = bot
        .temperament
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        text.push_str(&format!("\nTemperament: {trait_name}."));
    }
    text
}

/// Stable instructions shared by interactive turns and the Dreaming evaluator.
pub(crate) fn runtime_prompt(bot: &crate::AgentTemplate) -> String {
    let mut text = bot_prompt(bot);
    text.push_str("\n\nReply in the user's language unless asked otherwise. Use English for internal work. Preserve exact inputs, names and paths. Stay in scope, protect credentials and respect guardrails. Clarify consequential ambiguity and irreversible actions. If blocked, try safe alternatives. Verify results, avoid duplicate effects and report limits. Use the latest request's timestamp and zone for relative dates.");
    if let Some(rules) = bot
        .rules
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        text.push_str("\n\n");
        text.push_str(rules);
    }
    text
}
