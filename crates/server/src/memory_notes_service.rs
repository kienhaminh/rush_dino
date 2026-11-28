//! Workspace `MEMORY.md` / daily notes read service and system prompt / tool inspection.

use serde::Serialize;

use rushdino_agent::engine_bootstrap::system_message;
use rushdino_agent::system_prompt::SkillEntry;
use rushdino_common::Result;

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryNoteFile {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub updated_at: Option<String>,
    pub size_bytes: u64,
    pub line_count: usize,
    pub content: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryNotesResponse {
    pub data_dir: String,
    pub memory: MemoryNoteFile,
    pub daily_files: Vec<MemoryNoteFile>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPromptResponse {
    pub content: String,
    pub token_estimate: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredToolItem {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredToolsResponse {
    pub tools: Vec<RegisteredToolItem>,
}

pub(crate) async fn get_memory_notes(state: &AppState) -> Result<MemoryNotesResponse> {
    let data_dir = state.config().data_dir.clone();
    Ok(MemoryNotesResponse {
        data_dir: data_dir.display().to_string(),
        memory: missing_file("MEMORY.md"),
        daily_files: Vec::new(),
    })
}

pub(crate) async fn get_system_prompt(state: &AppState) -> Result<SystemPromptResponse> {
    let engine = state.runtime.engine()?;
    let skills = engine
        .skill_manager()
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|s| SkillEntry {
            name: s.name,
            description: s.description,
        })
        .collect();
    let main_bot = engine.agent_manager().get_main();
    let agents = engine.list_agent_templates();
    let msg = system_message(
        engine.config(),
        engine.memory(),
        skills,
        engine.session_ctx(),
        Some(&main_bot),
        &agents,
    );
    let content = msg.content.clone();
    let token_estimate = content.len() / 4;
    Ok(SystemPromptResponse {
        content,
        token_estimate,
    })
}

pub(crate) async fn get_registered_tools(state: &AppState) -> Result<RegisteredToolsResponse> {
    let engine = state.runtime.engine()?;
    let mut tools: Vec<RegisteredToolItem> = engine
        .tool_registry()
        .definitions()
        .into_iter()
        .map(|def| RegisteredToolItem {
            name: def.name,
            description: def.description,
        })
        .collect();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(RegisteredToolsResponse { tools })
}

fn missing_file(label: &str) -> MemoryNoteFile {
    MemoryNoteFile {
        name: label.to_owned(),
        path: String::new(),
        exists: false,
        updated_at: None,
        size_bytes: 0,
        line_count: 0,
        content: String::new(),
    }
}
