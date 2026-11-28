use uuid::Uuid;

use rushdino_common::models::{Message, Role, DESKTOP_CONVERSATION_ID};
use rushdino_common::Result;
use rushdino_providers::types::ToolDefinition;

use crate::{
    agent_manager::AgentTemplate,
    engine::AgentConfig,
    memory::MemoryManager,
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

/// Legacy OpenClaw onboarding files are retired; main runs directly from SQLite `bots`.
pub fn onboarding_done(_memory: &MemoryManager) -> bool {
    true
}

pub fn system_prompt_params(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    tool_defs: Vec<ToolDefinition>,
    main_bot: Option<&AgentTemplate>,
    agents: &[AgentTemplate],
) -> SystemPromptParams {
    let agent_prompt = main_bot
        .map(|bot| bot.system_prompt.trim())
        .filter(|prompt| !prompt.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| config.system_prompt.clone());

    let trim_opt = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let agent_temperament = main_bot.and_then(|bot| trim_opt(bot.temperament.as_deref()));
    let agent_rules = main_bot.and_then(|bot| trim_opt(bot.rules.as_deref()));
    let agent_owns = main_bot.and_then(|bot| trim_opt(bot.owns.as_deref()));
    let agent_anti_jobs = main_bot.and_then(|bot| trim_opt(bot.anti_jobs.as_deref()));
    let agent_oversight = main_bot
        .and_then(|bot| bot.oversight)
        .map(|level| level.as_str().to_owned());
    let agent_proof_requirements =
        main_bot.and_then(|bot| trim_opt(bot.proof_requirements.as_deref()));

    use crate::system_prompt::AgentEntry;
    let agent_entries: Vec<AgentEntry> = agents
        .iter()
        .map(|a| AgentEntry {
            name: a.name.clone(),
            description: a.description.clone(),
            icon: a.icon.clone(),
            claim_tags: a.claim_tags.clone(),
            owns: a.owns.clone(),
            oversight: a.oversight.map(|level| level.as_str().to_owned()),
        })
        .collect();

    SystemPromptParams {
        agent_prompt,
        agent_temperament,
        agent_rules,
        agent_owns,
        agent_anti_jobs,
        agent_oversight,
        agent_proof_requirements,
        tool_defs,
        skills,
        agents: agent_entries,
        ctx_files: vec![],
        truncation_warnings: vec![],
        workspace_dir: Some(memory.root().display().to_string()),
        user_preference_summary: None,
        guidance: None,
        pinned_instructions: None,
    }
}

pub fn system_message(
    config: &AgentConfig,
    memory: &MemoryManager,
    skills: Vec<SkillEntry>,
    session_ctx: &SessionToolContext,
    main_bot: Option<&AgentTemplate>,
    agents: &[AgentTemplate],
) -> Message {
    let params = system_prompt_params(
        config,
        memory,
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

    pub(crate) fn retire_bootstrap(&self) {
        if onboarding_done(&self.memory) {
            self.memory.delete_named("BOOTSTRAP.md");
        }
    }

    /// Main's base prompt without guidance/pins — used by Dreaming comprehension tests so
    /// candidate guidance can be substituted cleanly.
    pub(crate) async fn build_main_base_prompt_without_guidance(&self) -> Result<String> {
        let skills = resolve_skills_for_prompt(self.skill_manager.as_ref()).await;
        let main_bot = self.agent_manager.get_main();
        let agents = self.agent_manager.list();
        let tools = self.main_tooling();
        let params = system_prompt_params(
            &self.config,
            self.memory.as_ref(),
            skills,
            tools.active_definitions(),
            Some(&main_bot),
            &agents,
        );
        Ok(build_system_prompt(params))
    }

    /// Builds a deterministic flat system prompt directly from live SQLite bots, skills,
    /// guidance, pinned instructions, reply surface, host security mode, and selected run skills.
    pub(crate) async fn build_conversation_system_prompt(
        &self,
        conversation_id: &str,
        selected_skills: &[LoadedSkill],
        background: Option<crate::background_scope::BackgroundKind>,
        source: Option<&str>,
    ) -> Result<Message> {
        self.retire_bootstrap();
        let skills = resolve_skills_for_prompt(self.skill_manager.as_ref()).await;
        let main_bot = self.agent_manager.get_main();
        let agents = self.agent_manager.list();
        let tools = match background {
            Some(kind) => self.background_tooling(kind),
            None if conversation_id == DESKTOP_CONVERSATION_ID => self.session_ctx.for_main_chat(),
            None => self.session_ctx.for_main(),
        };
        let mut params = system_prompt_params(
            &self.config,
            self.memory.as_ref(),
            skills,
            tools.active_definitions(),
            Some(&main_bot),
            &agents,
        );
        let guidance = crate::dreaming::records::global_guidance_section(&self.pool, "main").await?;
        if !guidance.trim().is_empty() {
            params.guidance = Some(guidance);
        }
        if let Some(body) = self.pinned_instructions().section().await? {
            params.pinned_instructions = Some(crate::pinned_instructions::titled(&body));
        }

        let mut content = build_system_prompt(params);
        if source == Some("background") {
            content.push_str("\n\nYou are executing a UI action in a dedicated background session. Complete the requested work and report its result in this session. This is separate from the operator's Main conversation.");
        }
        if let Some(hint) = source.and_then(crate::reply_surface::reply_surface_hint) {
            content.push_str("\n\n");
            content.push_str(hint);
        }
        let security_mode = match self.process_launcher.guard.policy() {
            crate::caller::PermissionPolicy::Standard => "Standard",
            crate::caller::PermissionPolicy::AutoReview => "Auto Review",
            crate::caller::PermissionPolicy::FullAccess => "Full Access",
        };
        content.push_str(&format!("\n\nHost security mode: {security_mode}."));
        if let Some(selected_prompt) = super::assistant_runs::selected_skills_prompt(selected_skills) {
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
