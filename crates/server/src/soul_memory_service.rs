//! Soul/memory file operations and system prompt inspection service.

use std::{fs, path::Path};

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

use rushdino_agent::engine_bootstrap::system_message;
use rushdino_agent::memory_bootstrap::{build_bootstrap_context, build_truncation_warning_lines};
use rushdino_agent::system_prompt::SkillEntry;
use rushdino_common::{AppError, Result};

use crate::state::AppState;

/// Allowed core file names that can be written via the API.
const ALLOWED_CORE_FILES: &[&str] = &[
    "BOOTSTRAP.md",
    "SOUL.md",
    "MEMORY.md",
    "IDENTITY.md",
    "USER.md",
    "AGENTS.md",
    "TOOLS.md",
    "HEARTBEAT.md",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoulMemoryFile {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub updated_at: Option<String>,
    pub size_bytes: u64,
    pub line_count: usize,
    pub content: String,
}

/// A single context file as actually injected into the system prompt (post-truncation).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InjectedContextFile {
    pub label: String,
    pub content: String,
    pub truncated: bool,
    pub original_len: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoulMemoryStateResponse {
    pub data_dir: String,
    pub bootstrap: SoulMemoryFile,
    pub soul: SoulMemoryFile,
    pub memory: SoulMemoryFile,
    pub identity_files: Vec<SoulMemoryFile>,
    pub daily_files: Vec<SoulMemoryFile>,
    /// Files as actually injected into the system prompt (truncation applied).
    pub injected_context: Vec<InjectedContextFile>,
    pub truncation_warnings: Vec<String>,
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

pub(crate) async fn get_soul_memory_state(state: &AppState) -> Result<SoulMemoryStateResponse> {
    let data_dir = state.config().data_dir.clone();

    let bootstrap = read_file_snapshot(&data_dir.join("BOOTSTRAP.md"), "BOOTSTRAP.md")?;
    let soul = read_file_snapshot(&data_dir.join("SOUL.md"), "SOUL.md")?;
    let memory = read_file_snapshot(&data_dir.join("MEMORY.md"), "MEMORY.md")?;

    let identity_files = [
        "IDENTITY.md",
        "USER.md",
        "AGENTS.md",
        "TOOLS.md",
        "HEARTBEAT.md",
    ]
    .into_iter()
    .map(|name| read_file_snapshot(&data_dir.join(name), name))
    .collect::<Result<Vec<_>>>()?;

    let mut daily_files = fs::read_dir(data_dir.join("memory").join("daily"))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
        .map(|path| {
            let label = path
                .strip_prefix(&data_dir)
                .ok()
                .map(|relative| relative.display().to_string())
                .unwrap_or_else(|| path.display().to_string());
            read_file_snapshot(&path, &label)
        })
        .collect::<Result<Vec<_>>>()?;

    daily_files.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));

    // Build the injected context exactly as the engine does — same truncation applied.
    let (injected_context, truncation_warnings) = if let Ok(engine) = state.runtime.engine() {
        let startup_files = engine.memory().collect_startup_files();
        let ctx_files = build_bootstrap_context(
            startup_files,
            engine.config().bootstrap_max_chars,
            engine.config().bootstrap_total_max_chars,
        );
        let warnings = build_truncation_warning_lines(&ctx_files);
        let injected = ctx_files
            .into_iter()
            .map(|f| InjectedContextFile {
                label: f.label,
                content: f.content,
                truncated: f.truncated,
                original_len: f.original_len,
            })
            .collect();
        (injected, warnings)
    } else {
        (vec![], vec![])
    };

    Ok(SoulMemoryStateResponse {
        data_dir: data_dir.display().to_string(),
        bootstrap,
        soul,
        memory,
        identity_files,
        daily_files,
        injected_context,
        truncation_warnings,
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

pub(crate) fn write_core_file(
    state: &AppState,
    filename: &str,
    content: &str,
) -> Result<SoulMemoryFile> {
    // Validate that filename is in the allowed list (no path traversal)
    if !ALLOWED_CORE_FILES.contains(&filename) {
        return Err(AppError::Validation(format!(
            "filename '{filename}' is not an allowed core file"
        )));
    }

    rushdino_common::core_files::check_size(filename, content)?;
    let data_dir = state.config().data_dir.clone();
    let path = data_dir.join(filename);

    fs::write(&path, content)?;

    read_file_snapshot(&path, filename)
}

pub(crate) fn write_daily_memory_file(
    state: &AppState,
    date: &str,
    content: &str,
) -> Result<SoulMemoryFile> {
    let parsed_date = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| AppError::Validation("date must be a valid YYYY-MM-DD date".to_owned()))?;
    let canonical_date = parsed_date.format("%Y-%m-%d").to_string();
    if canonical_date != date {
        return Err(AppError::Validation(
            "date must be a valid YYYY-MM-DD date".to_owned(),
        ));
    }

    let data_dir = state.config().data_dir.clone();
    let daily_dir = data_dir.join("memory").join("daily");
    fs::create_dir_all(&daily_dir)?;

    let filename = format!("{canonical_date}.md");
    let path = daily_dir.join(&filename);
    fs::write(&path, content)?;

    let label = format!("memory/daily/{filename}");
    read_file_snapshot(&path, &label)
}

fn read_file_snapshot(path: &Path, label: &str) -> Result<SoulMemoryFile> {
    if !path.exists() {
        return Ok(SoulMemoryFile {
            name: label.to_owned(),
            path: path.display().to_string(),
            exists: false,
            updated_at: None,
            size_bytes: 0,
            line_count: 0,
            content: String::new(),
        });
    }

    let metadata = fs::metadata(path)?;
    let updated_at = metadata
        .modified()
        .ok()
        .map(DateTime::<Utc>::from)
        .map(|dt| dt.to_rfc3339());
    let content = fs::read_to_string(path)?;
    let line_count = content.lines().count();

    Ok(SoulMemoryFile {
        name: label.to_owned(),
        path: path.display().to_string(),
        exists: true,
        updated_at,
        size_bytes: metadata.len(),
        line_count,
        content,
    })
}
