//! Epochs: prompt snapshots a conversation keeps until a boundary.
pub mod diff;
pub mod retention;
mod store;

use rushdino_common::digest::sha256_hex;
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::ToolDefinition;
use serde::{Deserialize, Serialize};

use crate::{
    agent_manager::{AgentTemplate, OversightLevel},
    engine::AgentConfig,
    engine_bootstrap::{resolve_skills_for_prompt, system_prompt_params},
    memory::MemoryManager,
    skill_manager::SkillManager,
    system_prompt::{build_prompt_layers, PromptLayers, SystemPromptParams},
    tool_registry::SessionToolContext,
};

pub use store::{ConversationBinding, EpochStore};

/// Which system prompt a conversation gets. Agent turns (delegated and inbox
/// runs) leave out the agent index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptVariant {
    Operator,
    AgentTurn,
}

impl PromptVariant {
    fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::AgentTurn => "agent_turn",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "agent_turn" => Self::AgentTurn,
            _ => Self::Operator,
        }
    }
}

/// The prompt a new Epoch would freeze now. Every variant keeps the agents'
/// prompts; only the operator variant lists them in the agent index.
pub(crate) async fn prompt_snapshot(
    config: &AgentConfig,
    memory: &MemoryManager,
    skill_manager: &SkillManager,
    session_ctx: &SessionToolContext,
    main_bot: Option<&AgentTemplate>,
    agents: Vec<AgentTemplate>,
    variant: PromptVariant,
) -> EpochSnapshot {
    let tool_defs = session_ctx.active_definitions();
    let skills = if tool_defs.iter().any(|tool| tool.name == "skill_search") {
        Vec::new()
    } else {
        resolve_skills_for_prompt(skill_manager).await
    };
    let index = match variant {
        PromptVariant::Operator => agents.as_slice(),
        PromptVariant::AgentTurn => &[],
    };
    let params = system_prompt_params(config, memory, skills, tool_defs, main_bot, index);
    EpochSnapshot::build(params, agents)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochAgent {
    pub name: String,
    pub system_prompt: String,
    /// Frozen tool allowlist. For an unrestricted global agent this is the
    /// complete tool set available when the Epoch was captured. `None` marks
    /// an older snapshot that did not record capabilities and is unsafe for
    /// delegated sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversight: Option<OversightLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochSnapshot {
    pub layers: PromptLayers,
    /// Sorted by name.
    pub agents: Vec<EpochAgent>,
    pub tool_digest: String,
}

impl EpochSnapshot {
    pub(crate) fn build(params: SystemPromptParams, agents: Vec<AgentTemplate>) -> Self {
        let tool_digest = tool_digest(&params.tool_defs);
        let mut available_tools = params
            .tool_defs
            .iter()
            .map(|definition| definition.name.clone())
            .collect::<Vec<_>>();
        available_tools.sort();
        available_tools.dedup();
        let mut agents: Vec<EpochAgent> = agents
            .into_iter()
            .map(|agent| {
                let mut configured_tools = agent
                    .tools
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|tool| !tool.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                if configured_tools.is_empty() {
                    configured_tools.clone_from(&available_tools);
                }
                configured_tools.sort();
                configured_tools.dedup();
                EpochAgent {
                    name: agent.name,
                    system_prompt: agent.system_prompt,
                    tools: Some(configured_tools),
                    rules: agent.rules,
                    temperament: agent.temperament,
                    owns: agent.owns,
                    anti_jobs: agent.anti_jobs,
                    oversight: agent.oversight,
                    proof_requirements: agent.proof_requirements,
                }
            })
            .collect();
        agents.sort_by(|a, b| a.name.cmp(&b.name));
        Self {
            layers: build_prompt_layers(params),
            agents,
            tool_digest,
        }
    }

    pub fn digest(&self) -> String {
        let bytes = serde_json::to_vec(&(&self.layers, &self.agents, &self.tool_digest))
            .expect("epoch snapshot serializes");
        sha256_hex(bytes)
    }
}

#[derive(Debug, Clone)]
pub struct Epoch {
    pub id: String,
    pub digest: String,
    pub snapshot: EpochSnapshot,
}

impl Epoch {
    pub fn system_message(&self) -> Message {
        let layers = &self.snapshot.layers;
        let mut msg = Message::new(
            uuid::Uuid::new_v4().to_string(),
            Role::System,
            layers.full_prompt(),
        );
        msg.system_layers = Some(layers.as_vec());
        msg
    }

    pub fn agent(&self, name: &str) -> Option<&EpochAgent> {
        self.snapshot.agents.iter().find(|agent| agent.name == name)
    }

    pub fn require_agent(&self, name: &str) -> Result<&EpochAgent> {
        self.agent(name)
            .ok_or_else(|| AppError::Validation(format!("agent_not_in_epoch: {name}")))
    }

    pub fn agent_prompt(&self, name: &str) -> Option<&str> {
        self.agent(name).map(|agent| agent.system_prompt.as_str())
    }

    pub fn require_agent_prompt(&self, name: &str) -> Result<&str> {
        self.require_agent(name)
            .map(|agent| agent.system_prompt.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochStatus {
    pub epoch_id: Option<String>,
    /// Whether the next Epoch would differ; computed only on request, since it rebuilds the prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_changes: Option<bool>,
}

pub fn tool_digest(defs: &[ToolDefinition]) -> String {
    let mut sorted: Vec<_> = defs
        .iter()
        .map(|d| (&d.name, &d.description, &d.parameters))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let bytes = serde_json::to_vec(&("tool_search", sorted)).expect("tool definitions serialize");
    sha256_hex(bytes)
}

/// Ids of persisted history in a prepared request: everything but the system
/// prompt and ephemeral context.
pub fn history_ids(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role != Role::System && m.is_ephemeral != Some(true))
        .map(|m| m.id.clone())
        .collect()
}
