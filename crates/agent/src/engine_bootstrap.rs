use uuid::Uuid;

use rushdino_common::core_files;
use rushdino_common::models::{Message, Role, DESKTOP_CONVERSATION_ID};
use rushdino_common::templates::{self, get_template};
use rushdino_providers::types::ToolDefinition;

use crate::{
    engine::AgentConfig,
    memory::MemoryManager,
    skill_manager::SkillManager,
    system_prompt::{build_prompt_layers, PromptLayers, SkillEntry, SystemPromptParams},
    tool_registry::SessionToolContext,
};

/// Resolve skills for the system prompt: flat list of all registered skills sorted by name.
/// Installed skills the live configuration offers.
pub async fn resolve_skills_for_prompt(skill_manager: &SkillManager) -> Vec<SkillEntry> {
    installed_skills(skill_manager)
        .await
        .into_iter()
        .filter(|skill| !skill_manager.is_disabled(&skill.name))
        .collect()
}

pub async fn installed_skills(skill_manager: &SkillManager) -> Vec<SkillEntry> {
    let mut skills: Vec<SkillEntry> = skill_manager
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

pub fn title_from(input: &str) -> &str {
    if input.len() <= 60 {
        return input;
    }
    &input[..input.floor_char_boundary(60)]
}

/// Derive a human-readable title from a structured session ID.
/// Returns `None` for opaque UUIDs (fall back to first-message title).
///
/// Examples:
///   "desktop"                 → "Desktop"
///   "writer"                  → "Writer"
///   "code-reviewer"           → "Code Reviewer"
pub fn session_title_from_id(id: &str) -> Option<String> {
    // UUID: 36 chars, exactly 4 hyphens at fixed positions — use first-message title.
    if id.len() == 36 && id.chars().filter(|c| *c == '-').count() == 4 {
        return None;
    }
    if id == DESKTOP_CONVERSATION_ID {
        return Some("Desktop".to_owned());
    }
    // Agent name: "code-reviewer" → "Code Reviewer"
    Some(
        id.split('-')
            .map(capitalize_word)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn capitalize_word(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

pub fn system_prompt_layers(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    session_ctx: &SessionToolContext,
    agents: &[crate::agent_manager::AgentTemplate],
) -> PromptLayers {
    build_prompt_layers(system_prompt_params(
        config,
        memory,
        skills,
        session_ctx.active_definitions(),
        agents,
    ))
}

/// Onboarding ends once IDENTITY.md differs from its template; until then BOOTSTRAP.md leads the prompt.
pub fn onboarding_done(memory: &MemoryManager) -> bool {
    let template = get_template(templates::IDENTITY_MD).trim();
    memory
        .read_named("IDENTITY.md")
        .is_ok_and(|identity| identity.trim() != template)
}

pub fn system_prompt_params(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    tool_defs: Vec<ToolDefinition>,
    agents: &[crate::agent_manager::AgentTemplate],
) -> SystemPromptParams {
    let lead = if onboarding_done(memory) {
        "AGENTS.md"
    } else {
        "BOOTSTRAP.md"
    };
    let mut agent_prompt = [lead, "AGENTS.md"]
        .into_iter()
        .find_map(|name| {
            let content = memory.read_named(name).ok()?;
            Some(core_files::fit(name, &content))
        })
        .unwrap_or_else(|| config.system_prompt.clone());

    for name in ["SOUL.md", "IDENTITY.md"] {
        if let Ok(content) = memory.read_named(name) {
            if !content.trim().is_empty() {
                let content = core_files::fit(name, content.trim());
                agent_prompt.push_str(&format!("\n\n## {name}\n\n{content}"));
            }
        }
    }

    use crate::system_prompt::AgentEntry;
    let agent_entries: Vec<AgentEntry> = agents
        .iter()
        .map(|a| AgentEntry {
            name: a.name.clone(),
            description: a.description.clone(),
            icon: a.icon.clone(),
            claim_tags: a.claim_tags.clone(),
        })
        .collect();

    let user_preference_summary = memory
        .read_named("USER.md")
        .ok()
        .map(|content| core_files::fit("USER.md", &content));

    SystemPromptParams {
        agent_prompt,
        tool_defs,
        skills,
        agents: agent_entries,
        ctx_files: vec![],
        truncation_warnings: vec![],
        workspace_dir: Some(memory.root().display().to_string()),
        user_preference_summary,
    }
}

pub fn system_message(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    session_ctx: &SessionToolContext,
    agents: &[crate::agent_manager::AgentTemplate],
) -> Message {
    let layers = system_prompt_layers(config, memory, skills, session_ctx, agents);
    let content = layers.full_prompt();
    let mut msg = Message::new(Uuid::new_v4().to_string(), Role::System, content);
    msg.system_layers = Some(layers.as_vec());
    msg
}

pub fn user_message(input: &str) -> Message {
    Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_from_does_not_panic_on_multibyte_utf8() {
        // Each emoji is 4 bytes; 16 * 4 = 64 bytes, which straddles the 60-byte boundary.
        let emoji_str = "🎉".repeat(16);
        let result = title_from(&emoji_str);
        // Must not exceed 60 bytes.
        assert!(result.len() <= 60);
        // Must still be valid UTF-8 (not truncated mid-codepoint).
        assert!(std::str::from_utf8(result.as_bytes()).is_ok());
    }

    fn prompt_in(home: &std::path::Path) -> String {
        let memory = MemoryManager::new(home.to_path_buf());
        system_prompt_params(&AgentConfig::default(), &memory, vec![], vec![], &[]).agent_prompt
    }

    #[test]
    fn bootstrap_leads_the_prompt_only_until_the_identity_is_written() {
        let home = tempfile::tempdir().unwrap();
        rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
        assert!(prompt_in(home.path()).starts_with("# BOOTSTRAP.md"));

        std::fs::write(home.path().join("IDENTITY.md"), "# Identity\n\nI am Rex.").unwrap();
        let prompt = prompt_in(home.path());
        assert!(!prompt.contains("# BOOTSTRAP.md"), "{prompt}");
        assert!(prompt.contains("I am Rex."));
        assert!(
            home.path().join("BOOTSTRAP.md").exists(),
            "choosing a prompt deletes nothing"
        );
    }

    #[test]
    fn an_oversized_soul_reaches_the_prompt_cut_to_its_limit() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("AGENTS.md"), "# Agents").unwrap();
        std::fs::write(home.path().join("SOUL.md"), "s".repeat(5_000)).unwrap();
        let prompt = prompt_in(home.path());
        assert!(prompt.contains("SOUL.md is cut at 4000 characters"));
        assert!(!prompt.contains(&"s".repeat(4_001)));
    }

    #[tokio::test]
    async fn freshly_initialized_home_discovers_embedded_workflow_skill() {
        let home = tempfile::tempdir().unwrap();
        rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
        let skill_manager = SkillManager::new(home.path().join("skills"));

        let listed = resolve_skills_for_prompt(&skill_manager).await;
        assert!(listed.iter().any(|skill| {
            skill.name == "workflow-orchestration" && skill.description.contains("durable")
        }));
        let loaded = skill_manager.load("workflow-orchestration").unwrap();
        assert!(loaded.instructions.contains("Graph shape"));
        assert_eq!(
            loaded.tools.unwrap(),
            vec![
                "task",
                "workflow",
                "project",
                "read",
                "conversation_history",
                "library_search",
                "spec"
            ]
        );
    }
}
