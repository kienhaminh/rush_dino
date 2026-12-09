use uuid::Uuid;

use rushdino_common::models::{Message, Role};
use rushdino_common::Result;
use rushdino_providers::types::ToolDefinition;

use crate::{
    agent_manager::AgentTemplate,
    engine::AgentConfig,
    skill_manager::{LoadedSkill, SkillManager},
    system_prompt::{build_system_prompt, SkillEntry, SystemPromptParams},
    tool_registry::SessionToolContext,
};

/// Resolve skills for the system prompt: flat list of all registered skills sorted by name.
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

pub fn bot_system_prompt_params(
    default_system_prompt: &str,
    workspace_dir: &std::path::Path,
    skills: Vec<SkillEntry>,
    tool_defs: Vec<ToolDefinition>,
    active_bot: Option<&AgentTemplate>,
    agents: &[AgentTemplate],
) -> SystemPromptParams {
    let active_id = active_bot.map(|bot| bot.name.as_str());
    let agent_prompt = active_bot
        .map(|bot| bot.system_prompt.trim())
        .filter(|prompt| !prompt.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| default_system_prompt.to_owned());

    let trim_opt = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let agent_temperament = active_bot.and_then(|bot| trim_opt(bot.temperament.as_deref()));
    let agent_rules = active_bot.and_then(|bot| trim_opt(bot.rules.as_deref()));

    use crate::system_prompt::AgentEntry;
    let agent_entries: Vec<AgentEntry> = agents
        .iter()
        .filter(|a| Some(a.name.as_str()) != active_id)
        .map(|a| AgentEntry {
            id: Some(a.name.clone()),
            name: a.display_name.clone().unwrap_or_else(|| a.name.clone()),
            description: a.description.clone(),
            icon: a.icon.clone(),
            claim_tags: a.claim_tags.clone(),
        })
        .collect();

    SystemPromptParams {
        agent_prompt,
        agent_temperament,
        agent_rules,
        self_notes: None,
        assigned_skills: None,
        tool_defs,
        skills,
        agents: agent_entries,
        workspace_dir: Some(workspace_dir.display().to_string()),
        recent_task_log: None,
        user_preference_summary: None,
        guidance: None,
        pinned_instructions: None,
    }
}

pub fn system_prompt_params(
    config: &AgentConfig,
    home_dir: &std::path::Path,
    skills: Vec<SkillEntry>,
    tool_defs: Vec<ToolDefinition>,
    main_bot: Option<&AgentTemplate>,
    agents: &[AgentTemplate],
) -> SystemPromptParams {
    // A bot without a workspace of its own starts in the home's `work` folder.
    bot_system_prompt_params(
        &config.system_prompt,
        &home_dir.join(rushdino_common::init::WORK_DIR),
        skills,
        tool_defs,
        main_bot,
        agents,
    )
}

pub fn system_message(
    config: &AgentConfig,
    home_dir: &std::path::Path,
    skills: Vec<SkillEntry>,
    session_ctx: &SessionToolContext,
    main_bot: Option<&AgentTemplate>,
    agents: &[AgentTemplate],
) -> Message {
    let params = system_prompt_params(
        config,
        home_dir,
        skills,
        session_ctx.active_definitions(),
        main_bot,
        agents,
    );
    let content = build_system_prompt(params);
    let mut msg = Message::new(Uuid::new_v4().to_string(), Role::System, content);
    msg.cache_breakpoint = Some(true);
    msg
}

pub fn user_message(input: &str) -> Message {
    Message::new(Uuid::new_v4().to_string(), Role::User, input.to_owned())
}

impl super::AgentEngine {
    /// Main's basic tools (ADR 0045).
    pub(crate) fn main_tooling(&self) -> std::sync::Arc<SessionToolContext> {
        std::sync::Arc::new(self.session_ctx.for_main())
    }

    /// Main's base prompt without guidance/pins — used by Dreaming comprehension tests so
    /// candidate guidance can be substituted cleanly.
    pub(crate) async fn build_main_base_prompt_without_guidance(&self) -> Result<String> {
        let main_bot = self.agent_manager.get_main();
        let agents = self.agent_manager.list();
        let tools = self.main_tooling();
        let tool_defs = tools.active_definitions();
        let skills = if tool_defs.iter().any(|t| t.name == "skill_search") {
            Vec::new()
        } else {
            resolve_skills_for_prompt(self.skill_manager.as_ref()).await
        };
        let params = system_prompt_params(
            &self.config,
            &self.home_dir,
            skills,
            tool_defs,
            Some(&main_bot),
            &agents,
        );
        Ok(build_system_prompt(params))
    }

    /// Builds a deterministic flat system prompt directly from live SQLite bots, skills,
    /// guidance, pinned instructions, reply surface, and selected run skills.
    pub(crate) async fn build_conversation_system_prompt(
        &self,
        conversation_id: &str,
        selected_skills: &[LoadedSkill],
        background: Option<crate::background_scope::BackgroundKind>,
        source: Option<&str>,
    ) -> Result<Message> {
        let main_bot = self.agent_manager.get_main();
        let agents = self.agent_manager.list();
        let mut tools = match background {
            Some(kind) => self.background_tooling(kind),
            None => self.session_ctx.for_main(),
        };
        // The prompt names only the tools the turn keeps (the react loop enforces the same).
        if let Some(channel) = crate::channel_turn::channel_of_conversation(conversation_id) {
            let scope = crate::channel_turn::channel_tools(Some(self.pool.as_ref()), channel).await;
            if scope == crate::channel_turn::ChannelTools::Restricted {
                tools = crate::channel_turn::restrict(&tools);
            }
        }
        let tool_defs = tools.active_definitions();
        let skills = if tool_defs.iter().any(|t| t.name == "skill_search") {
            Vec::new()
        } else {
            resolve_skills_for_prompt(self.skill_manager.as_ref()).await
        };
        let mut params = system_prompt_params(
            &self.config,
            &self.home_dir,
            skills,
            tool_defs,
            Some(&main_bot),
            &agents,
        );
        let task_memory = crate::agent_task_memory::AgentTaskMemory::new(self.pool.clone());
        let pins = self.pinned_instructions();
        let (guidance_res, pins_res, self_notes) = tokio::join!(
            crate::dreaming::records::global_guidance_section(&self.pool, "main"),
            async {
                if source != Some("channel") {
                    pins.section().await
                } else {
                    Ok(None)
                }
            },
            task_memory.load_bot_memory("main"),
        );
        let guidance = guidance_res?;
        if !guidance.trim().is_empty() {
            params.guidance = Some(guidance);
        }
        if let Some(body) = pins_res? {
            params.pinned_instructions = Some(crate::pinned_instructions::titled(&body));
        }
        params.self_notes = self_notes;

        let mut content = build_system_prompt(params);
        if source == Some("background") {
            content.push_str("\n\nYou are executing a UI action in a dedicated background session. Complete the requested work and report its result in this session. This is separate from the operator's Main conversation.");
        }
        if let Some(hint) = source.and_then(crate::reply_surface::reply_surface_hint) {
            content.push_str("\n\n");
            content.push_str(hint);
        }
        if let Some(selected_prompt) =
            super::assistant_runs::selected_skills_prompt(selected_skills)
        {
            content.push_str("\n\n");
            content.push_str(&selected_prompt);
        }

        let mut msg = Message::new(Uuid::new_v4().to_string(), Role::System, content);
        msg.cache_breakpoint = Some(true);
        Ok(msg)
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
