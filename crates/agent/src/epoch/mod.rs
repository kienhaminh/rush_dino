//! Epochs: prompt snapshots a conversation or Plan run keeps until a boundary.
pub mod diff;
mod learning;
pub mod retention;
mod store;

use chrono::{DateTime, Local, NaiveTime, Utc};
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::ToolDefinition;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    agent_manager::AgentTemplate,
    engine::AgentConfig,
    engine_bootstrap::{resolve_skills_for_prompt, system_prompt_params},
    memory::MemoryManager,
    skill_manager::SkillManager,
    system_prompt::{build_prompt_layers, PromptLayers, SystemPromptParams},
    tool_registry::SessionToolContext,
};

pub use store::{ConversationBinding, EpochStore};

/// Which system prompt a conversation gets. Agent turns run from tools
/// (`session_send`, `cron_manage`) leave out the agent index.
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
    agents: Vec<AgentTemplate>,
    variant: PromptVariant,
) -> EpochSnapshot {
    let skills = resolve_skills_for_prompt(skill_manager).await;
    let index = match variant {
        PromptVariant::Operator => agents.as_slice(),
        PromptVariant::AgentTurn => &[],
    };
    let params = system_prompt_params(
        config,
        memory,
        skills,
        session_ctx.active_definitions(),
        index,
    );
    EpochSnapshot::build(params, agents)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochAgent {
    pub name: String,
    pub system_prompt: String,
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
        let mut agents: Vec<EpochAgent> = agents
            .into_iter()
            .map(|agent| EpochAgent {
                name: agent.name,
                system_prompt: agent.system_prompt,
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
        format!("{:x}", Sha256::digest(bytes))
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

    pub fn agent_prompt(&self, name: &str) -> Option<&str> {
        self.snapshot
            .agents
            .iter()
            .find(|agent| agent.name == name)
            .map(|agent| agent.system_prompt.as_str())
    }

    pub fn require_agent_prompt(&self, name: &str) -> Result<&str> {
        self.agent_prompt(name)
            .ok_or_else(|| AppError::Validation(format!("agent_not_in_epoch: {name}")))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochStatus {
    pub epoch_id: Option<String>,
    pub pending_changes: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochRefresh {
    pub epoch_id: String,
    pub previous_epoch_id: Option<String>,
    pub pending_changes: bool,
}

pub fn tool_digest(defs: &[ToolDefinition]) -> String {
    let mut sorted: Vec<_> = defs
        .iter()
        .map(|d| (&d.name, &d.description, &d.parameters))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let bytes = serde_json::to_vec(&("tool_search", sorted)).expect("tool definitions serialize");
    format!("{:x}", Sha256::digest(bytes))
}

/// `HH:MM` or `HH:MM:SS`, local time.
pub fn parse_window(window: &str) -> Option<NaiveTime> {
    let window = window.trim();
    let parsed = NaiveTime::parse_from_str(window, "%H:%M:%S")
        .or_else(|_| NaiveTime::parse_from_str(window, "%H:%M"))
        .ok();
    if parsed.is_none() {
        tracing::warn!(
            window,
            "invalid [prompt] epoch_window; scheduled epoch boundaries are off"
        );
    }
    parsed
}

/// The most recent scheduled window start at or before `now`, in UTC.
pub fn last_window_start(now: DateTime<Local>, time: NaiveTime) -> Option<DateTime<Utc>> {
    let today = now.date_naive().and_time(time);
    let start = today.and_local_timezone(Local).earliest()?;
    let start = if start > now {
        (today - chrono::Duration::days(1))
            .and_local_timezone(Local)
            .earliest()?
    } else {
        start
    };
    Some(start.with_timezone(&Utc))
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

/// Compaction replaced part of the history the request started with.
pub fn history_compacted(history_ids: &[String], after: &[Message]) -> bool {
    history_ids
        .iter()
        .any(|id| !after.iter().any(|m| &m.id == id))
}
