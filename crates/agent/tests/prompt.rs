use rushdino_agent::prompt::{BotIdentity, SYSTEM_PROMPT};
use rushdino_common::models::Role;

#[test]
fn minimal_identity_appends_shared_system_prompt() {
    let prompt = BotIdentity {
        name: "Dino",
        instructions: None,
        tone: None,
    }
    .system_prompt();
    assert_eq!(
        prompt,
        format!("# Identity\n\nYou are Dino.\n\n{}", SYSTEM_PROMPT.trim())
    );
}

#[test]
fn blank_name_defaults_to_assistant_and_includes_optional_sections() {
    let prompt = BotIdentity {
        name: "  ",
        instructions: Some("  Focus on Rust.  "),
        tone: Some("  Direct. "),
    }
    .system_prompt();
    assert!(prompt.starts_with("# Identity\n\nYou are Assistant."));
    assert!(prompt.contains("\n\n## Instructions\n\nFocus on Rust."));
    assert!(prompt.contains("\n\n## Tone\n\nDirect."));
    assert!(prompt.ends_with(SYSTEM_PROMPT.trim()));
}

#[test]
fn system_message_sets_role_and_cache_breakpoint() {
    let msg = BotIdentity {
        name: "Dino",
        instructions: None,
        tone: None,
    }
    .system_message();
    assert_eq!(msg.role, Role::System);
    assert_eq!(msg.cache_breakpoint, Some(true));
    assert!(msg.content.contains(SYSTEM_PROMPT.trim()));
}
