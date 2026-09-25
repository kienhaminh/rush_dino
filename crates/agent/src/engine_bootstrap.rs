use uuid::Uuid;

use rushdino_common::models::{Message, Role, MAIN_CONVERSATION_ID};

use crate::{
    engine::AgentConfig,
    memory::MemoryManager,
    memory_bootstrap::clamp_to_char_boundary,
    skill_manager::SkillManager,
    system_prompt::{build_system_prompt, SkillEntry, SystemPromptParams},
    tool_registry::SessionToolContext,
};

/// Resolve skills for the system prompt: flat list of all registered skills.
pub async fn resolve_skills_for_prompt(
    skill_manager: &SkillManager,
    _user_input: &str,
) -> Vec<SkillEntry> {
    // Flat list of all skills
    skill_manager
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect()
}

pub fn title_from(input: &str) -> &str {
    if input.len() <= 60 {
        return input;
    }
    &input[..clamp_to_char_boundary(input, 60)]
}

/// Derive a human-readable title from a structured session ID.
/// Returns `None` for opaque UUIDs (fall back to first-message title).
///
/// Examples:
///   "main"                    → "Main"
///   "writer"                  → "Writer"
///   "code-reviewer"           → "Code Reviewer"
pub fn session_title_from_id(id: &str) -> Option<String> {
    // UUID: 36 chars, exactly 4 hyphens at fixed positions — use first-message title.
    if id.len() == 36 && id.chars().filter(|c| *c == '-').count() == 4 {
        return None;
    }
    if id == MAIN_CONVERSATION_ID {
        return Some("Main".to_owned());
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

pub fn system_message(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    session_ctx: &SessionToolContext,
    agents: &[crate::agent_manager::AgentTemplate],
) -> Message {
    // BOOTSTRAP.md, if present, replaces the agent prompt but still gets the full
    // system prompt (tooling, skills) so the agent can use tools — including
    // shell_exec to delete BOOTSTRAP.md once first-run setup is complete.
    let agent_prompt = memory
        .read_named("BOOTSTRAP.md")
        .or_else(|_| memory.read_named("AGENTS.md"))
        .unwrap_or_else(|_| config.system_prompt.clone());

    let tool_defs = session_ctx.active_definitions(); // already sorted

    // Map AgentTemplate slice → AgentEntry vec for the system prompt renderer.
    use crate::system_prompt::AgentEntry;
    let agent_entries: Vec<AgentEntry> = agents
        .iter()
        .map(|a| AgentEntry {
            name: a.name.clone(),
            description: a.description.clone(),
            icon: a.icon.clone(),
        })
        .collect();

    let content = build_system_prompt(SystemPromptParams {
        agent_prompt,
        tool_defs,
        skills,
        agents: agent_entries,
        ctx_files: vec![],
        truncation_warnings: vec![],
        workspace_dir: Some(memory.root().display().to_string()),
    });

    Message::new(Uuid::new_v4().to_string(), Role::System, content)
}

pub fn user_message(input: &str) -> Message {
    Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_message_includes_agents_when_provided() {
        use crate::agent_manager::AgentTemplate;
        let config = AgentConfig::default();
        let temp = tempfile::tempdir().unwrap();
        let memory = MemoryManager::new(temp.path().to_owned());
        let session_ctx = SessionToolContext::new(vec![]);
        let agents = vec![AgentTemplate {
            name: "researcher".to_owned(),
            description: "Research specialist".to_owned(),
            system_prompt: String::new(),
            icon: Some("📚".to_owned()),
            tools: None,
            skills: None,
            color: None,
            model: None,
            inbox_enabled: false,
            claim_tags: None,
            sandbox_policy: None,
        }];
        let msg = system_message(&config, &memory, vec![], &session_ctx, &agents);
        assert!(msg.content.contains("researcher"));
        assert!(msg.content.contains("Available Agents"));
    }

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

    #[test]
    fn title_from_short_string_unchanged() {
        assert_eq!(title_from("hello"), "hello");
    }

    #[test]
    fn title_from_ascii_60_chars() {
        let s = "a".repeat(80);
        let result = title_from(&s);
        assert_eq!(result.len(), 60);
    }

    #[tokio::test]
    async fn freshly_initialized_home_discovers_embedded_workflow_skill() {
        let home = tempfile::tempdir().unwrap();
        rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
        let skill_manager = SkillManager::new(home.path().join("skills"));

        let listed = resolve_skills_for_prompt(&skill_manager, "plan a workflow").await;
        assert!(listed.iter().any(|skill| {
            skill.name == "workflow-orchestration" && skill.description.contains("durable")
        }));
        let loaded = skill_manager.load("workflow-orchestration").unwrap();
        assert!(loaded.instructions.contains("Graph shape"));
        assert_eq!(
            loaded.tools.unwrap(),
            vec!["work", "read", "conversation_history"]
        );
    }
}
