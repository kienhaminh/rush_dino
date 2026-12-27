use pulldown_cmark::HeadingLevel;
use rushdino_common::{
    bot_identity::{headings, identity_markdown, instructions_body},
    chat_prompt, AppError, Result,
};

use crate::AgentTemplate;

/// Accept pasted profiles with our generated introduction, but never retain a second name.
pub(crate) fn editable_body(slug: &str, display: Option<&str>, text: &str) -> Result<String> {
    let body = instructions_body(slug, display, text);
    if text
        .trim_start()
        .lines()
        .next()
        .is_some_and(|line| line.trim_end() == "# Identity")
        && body.lines().next().is_some_and(|line| {
            line.strip_prefix("You are ")
                .and_then(|s| s.strip_suffix('.'))
                .is_some_and(|name| {
                    !name.contains(char::is_whitespace)
                        || name.chars().next().is_some_and(char::is_uppercase)
                })
        })
    {
        return Err(AppError::Validation(
            "The # Identity introduction disagrees with the bot name. Omit the generated introduction and edit only the body.".into(),
        ));
    }
    Ok(body.to_owned())
}

/// Validate the assembled profile only when the editable instructions change.
pub(crate) fn validate_profile(bot: &AgentTemplate) -> Result<()> {
    let markdown = bot_prompt(bot);
    let mut responsibilities = false;
    // The first heading is always the generated Identity.
    for (level, title, _) in headings(&markdown).skip(1) {
        if level == HeadingLevel::H1
            && ["Identity", "Environment"]
                .into_iter()
                .chain(
                    SYSTEM_PROMPT
                        .lines()
                        .filter_map(|line| line.strip_prefix("# ")),
                )
                .any(|reserved| title.eq_ignore_ascii_case(reserved))
        {
            return Err(AppError::Validation(format!(
                "RushDino supplies # {title}. Use a bot-specific heading instead."
            )));
        }
        if level == HeadingLevel::H2 && title.eq_ignore_ascii_case("Responsibilities") {
            if responsibilities {
                return Err(AppError::Validation(
                    "Keep responsibilities in one section of instructions.md.".into(),
                ));
            }
            responsibilities = true;
        }
    }
    Ok(())
}

/// A single bot's instructions.md, independent of the conversation and shared rules.
pub fn bot_prompt(bot: &AgentTemplate) -> String {
    let body = instructions_body(&bot.slug, bot.display_name.as_deref(), &bot.system_prompt);
    let mut text = identity_markdown(&bot.label(), "");
    append_section(&mut text, "Instructions", body);
    if let Some(trait_name) = bot
        .temperament
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        append_section(
            &mut text,
            "Tone",
            &format!(chat_prompt!(identity.temperament), trait_name = trait_name),
        );
    }
    text
}

fn append_section(text: &mut String, heading: &str, body: &str) {
    let body = body.trim();
    if body.is_empty() {
        return;
    }
    text.push_str("\n\n");
    if !body.starts_with('#') {
        text.push_str(&format!("## {heading}\n\n"));
    }
    text.push_str(body);
}

pub const SYSTEM_PROMPT: &str = include_str!("../../../catalog/prompts/system.md");

/// Stable across audiences. Directory metadata is only available through roster lookup.
pub fn runtime_prompt(bot: &AgentTemplate) -> String {
    let mut text = bot_prompt(bot);
    text.push_str("\n\n");
    text.push_str(SYSTEM_PROMPT.trim());
    text
}

#[test]
fn renamed_main_retains_legacy_voice_and_custom_text() {
    let legacy = "You are Dino, a concise, capable local-first AI assistant.";
    let body = |text| instructions_body("main", Some("Dino Prime"), text);
    assert_eq!(
        body(legacy),
        "You are a concise, capable local-first AI assistant."
    );
    let custom = format!("{legacy} Ask before sending.");
    assert_eq!(body(&custom), custom);
}

#[test]
fn stored_and_editable_markdown_produce_the_same_identity() {
    let mut bot = crate::agent_manager::default_main_template();
    let body = "## Personality\n\nFriendly.\n\n## Responsibilities\n\n- Keep examples short.";
    bot.system_prompt = body.to_owned();
    let markdown = identity_markdown("Dino", body);
    assert_eq!(bot_prompt(&bot), markdown);
    bot.system_prompt = markdown.clone();
    assert_eq!(bot_prompt(&bot), markdown);
    assert_eq!(instructions_body("main", Some("Dino"), &markdown), body);
    assert_eq!(
        instructions_body("main", None, "# Identity notes\nFree form."),
        "# Identity notes\nFree form."
    );
    assert_eq!(
        instructions_body(
            "data-bot",
            None,
            "# Identity\r\n\r\nYou are Data Bot.\r\n\r\nNotes."
        ),
        "Notes."
    );
}

#[test]
fn editable_markdown_keeps_custom_sections_and_ignores_examples() {
    let mut bot = crate::agent_manager::default_main_template();
    let text = "# Identity\n\nYou are Dino.\n\n## What I know\n\n> # Identity\n\n~~~md\n# Environment\n## Responsibilities\n~~~";
    bot.system_prompt = editable_body("main", Some("Dino"), text).unwrap();
    assert!(bot.system_prompt.starts_with("## What I know"));
    assert!(validate_profile(&bot).is_ok());
    let role = "You are a careful reviewer.";
    assert_eq!(editable_body("main", Some("Dino"), role).unwrap(), role);
}

#[test]
fn tone_preserves_multiword_and_punctuated_temperaments() {
    let mut bot = crate::agent_manager::default_main_template();
    for trait_name in [
        "calm",
        "Meticulous, candid and constructive.",
        "Kỹ tính, nhẹ nhàng",
    ] {
        bot.temperament = Some(trait_name.into());
        let prompt = bot_prompt(&bot);
        assert!(prompt.contains(&format!("\n\n{trait_name}")));
        assert_eq!(prompt.matches("## Tone").count(), 1);
    }
}
