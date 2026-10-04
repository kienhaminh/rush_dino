use std::{
    collections::HashSet,
    fs,
    path::{Path as FsPath, PathBuf},
};

use axum::{
    extract::Path,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use rushdino_agent::safety::ItemKind;
use rushdino_common::{AppError, Result};
use rushdino_security::policy::types::SandboxPolicy;

use crate::routes::skills::is_built_in_skill_name;
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListItem {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub workspace: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SandboxPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<String>,
    pub inbox_enabled: bool,
    pub data_capable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_tags: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperament: Option<String>,
    /// The capability tier chosen for this agent: fast, balanced or deep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_tier: Option<String>,
    /// An exact model name pinned on this agent, which wins over the tier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The model the next turn runs on, and whether it is `pinned`, from the `tier` or the `default`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<&'static str>,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub team_role: Option<String>,
    pub manager_agent_id: Option<String>,
    #[serde(flatten)]
    pub health: rushdino_agent::safety::ItemHealth,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeResponse {
    pub files: Vec<AgentFileRecord>,
    pub tools_profile: String,
    pub tool_sections: Vec<AgentToolSection>,
    pub skills: Vec<AgentSkillRecord>,
    pub channels: Vec<AgentChannelRecord>,
    pub cron_status: AgentCronStatus,
    pub cron_jobs: Vec<AgentCronJob>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileRecord {
    pub name: String,
    pub path: String,
    pub size: String,
    pub updated_at: String,
    pub missing: bool,
    pub content: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolRecord {
    pub id: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolSection {
    pub id: String,
    pub label: String,
    pub tools: Vec<AgentToolRecord>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkillRecord {
    pub name: String,
    pub description: String,
    pub group: String,
    pub source: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChannelRecord {
    pub id: String,
    pub label: String,
    pub accounts: Vec<AgentChannelAccount>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChannelAccount {
    pub account_id: String,
    pub name: String,
    pub connected: bool,
    pub configured: bool,
    pub enabled: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCronStatus {
    pub enabled: bool,
    pub jobs: i64,
    pub next_wake: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCronJob {
    pub id: String,
    pub name: String,
    pub description: String,
    pub schedule: String,
    pub enabled: bool,
    pub next_run: String,
    pub state: String,
    pub payload: String,
}

pub async fn list_agents(State(state): State<AppState>) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    let config = state.config();
    let mut items = engine.list_agent_templates();
    items.sort_by(|a, b| a.name.cmp(&b.name));

    let agents_dir = config.data_dir.join("agents");
    let mut health = state
        .orchestration
        .safety
        .auto_pause
        .health_map(ItemKind::Agent)
        .await?;
    let mut mapped = items
        .into_iter()
        .map(|agent| {
            let workspace = agent_workspace(&agents_dir, &agent.name);
            let agent_health = health.remove(&agent.name).unwrap_or_default();
            let choice = engine.resolve_agent_model(&agent);
            AgentListItem {
                health: agent_health,
                resolved_model: Some(choice.model),
                model_source: Some(choice.source),
                ..agent_to_list_item(agent, workspace)
            }
        })
        .collect::<Vec<_>>();
    for agent in &mut mapped {
        project_owner(agent, state.pool().as_ref()).await?;
    }

    Ok(Json(serde_json::json!({ "items": mapped })))
}

/// Clears an auto-pause and the Agent's consecutive-failure count.
pub async fn resume_agent(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentListItem>> {
    let engine = state.engine()?;
    let agent = engine
        .get_agent_template(&id)
        .ok_or_else(|| AppError::NotFound(format!("unknown agent: {id}")))?;
    let auto_pause = &state.orchestration.safety.auto_pause;
    auto_pause.reset(ItemKind::Agent, &id).await?;
    let workspace = agent_workspace(&state.config().data_dir.join("agents"), &id);
    let choice = engine.resolve_agent_model(&agent);
    let mut item = AgentListItem {
        health: auto_pause.health(ItemKind::Agent, &id).await?,
        resolved_model: Some(choice.model),
        model_source: Some(choice.source),
        ..agent_to_list_item(agent, workspace)
    };
    project_owner(&mut item, state.pool().as_ref()).await?;
    Ok(Json(item))
}

pub async fn get_agent_runtime(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<AgentRuntimeResponse>> {
    let engine = state.engine()?;
    let config = state.config();
    if !is_valid_agent_id(&id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    let agent = engine
        .get_agent_template(&id)
        .ok_or_else(|| AppError::Validation(format!("unknown agent: {id}")))?;

    let agents_dir = config.data_dir.join("agents");
    let file = read_agent_file_record(&agents_dir, &id);
    let mut files = vec![file];

    // Add workspace files
    for ws_file in [
        "SOUL.md",
        "AGENTS.md",
        "USER.md",
        "IDENTITY.md",
        "TOOLS.md",
        "HEARTBEAT.md",
    ] {
        files.push(read_workspace_file_record(&agents_dir, &id, ws_file));
    }

    let allowed_tool_ids = parse_runtime_tool_ids(agent.tools.as_deref());
    let allowed_tool_refs = allowed_tool_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    let member = engine.project_team.owner_of(&id).await?;
    let teammate_context = match member.as_ref().map(|member| member.role.as_str()) {
        Some("pm") => engine.session_ctx().for_project_pm(&allowed_tool_refs),
        Some(_) => engine
            .session_ctx()
            .for_project_specialist(&allowed_tool_refs),
        None => engine.session_ctx().for_teammate(&allowed_tool_refs),
    };
    let teammate_tool_ids = teammate_context
        .pool_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect::<HashSet<_>>();
    let built_in_tool_ids = engine
        .tool_registry
        .names()
        .into_iter()
        .collect::<HashSet<_>>();
    let external_tool_ids = engine
        .tool_registry
        .external_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect::<HashSet<_>>();
    let mut runtime_tools = engine
        .tool_registry
        .definitions()
        .into_iter()
        .map(|definition| {
            let id = definition.name;
            AgentToolRecord {
                enabled: teammate_tool_ids.contains(&id) && !engine.tool_registry.is_disabled(&id),
                source: if built_in_tool_ids.contains(&id) {
                    "core".to_owned()
                } else if external_tool_ids.contains(&id) {
                    "external".to_owned()
                } else {
                    "core".to_owned()
                },
                label: id.clone(),
                id,
                description: definition.description,
            }
        })
        .collect::<Vec<_>>();
    runtime_tools.retain(|tool| tool.id != "tool_search");
    runtime_tools.push(AgentToolRecord {
        id: "tool_search".to_owned(),
        label: "tool_search".to_owned(),
        description: "Find tools by exact name or English keywords describing a capability."
            .to_owned(),
        enabled: !engine.tool_registry.is_disabled("tool_search"),
        source: "runtime".to_owned(),
    });
    let tool_sections = build_runtime_tool_sections(runtime_tools, agent.tools.as_deref());

    let mut skills: Vec<AgentSkillRecord> = build_runtime_skills(
        engine
            .list_skills()
            .unwrap_or_default()
            .into_iter()
            .map(|skill| {
                let built_in = is_built_in_skill_name(&skill.name);
                AgentSkillRecord {
                    name: skill.name,
                    description: skill.description,
                    group: if built_in {
                        "built-in".to_owned()
                    } else {
                        "workspace".to_owned()
                    },
                    source: if built_in {
                        "builtin".to_owned()
                    } else {
                        "workspace".to_owned()
                    },
                    enabled: true,
                }
            })
            .collect(),
        agent.skills.as_deref(),
    );
    skills.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(Json(AgentRuntimeResponse {
        files,
        tools_profile: "runtime".to_owned(),
        tool_sections,
        skills,
        channels: Vec::new(),
        cron_status: AgentCronStatus {
            enabled: false,
            jobs: 0,
            next_wake: "n/a".to_owned(),
        },
        cron_jobs: Vec::new(),
    }))
}

#[derive(Debug, serde::Deserialize)]
pub struct UpdateAgentFileRequest {
    pub content: String,
}

pub async fn update_agent_file(
    Path((agent_id, file_name)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateAgentFileRequest>,
) -> Result<Json<AgentFileRecord>> {
    let config = state.config();
    if !is_valid_agent_id(&agent_id)
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.is_empty()
    {
        return Err(AppError::Validation(
            "invalid agent id or filename".to_owned(),
        ));
    }

    let agents_dir = config.data_dir.join("agents");

    // Determine path based on if it's the core agent definition or a workspace file
    let path = if is_agent_definition_file(&file_name, &agent_id) {
        agent_definition_path(&agents_dir, &agent_id)
    } else {
        let workspace_dir = agents_dir.join(&agent_id);
        fs::create_dir_all(&workspace_dir)
            .map_err(|e| AppError::Agent(format!("failed to create workspace dir: {e}")))?;
        workspace_dir.join(&file_name)
    };

    fs::write(&path, &payload.content)
        .map_err(|e| AppError::Agent(format!("failed to write file: {e}")))?;

    let record = if is_agent_definition_file(&file_name, &agent_id) {
        read_agent_file_record(&agents_dir, &agent_id)
    } else {
        read_workspace_file_record(&agents_dir, &agent_id, &file_name)
    };

    Ok(Json(record))
}

/// The agent's Lottie avatar, as the `avatar` skill saved it at `avatars/<id>.lottie.json` in the
/// agent's workspace. An agent that has none answers 404.
pub async fn get_agent_avatar(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Response> {
    if !is_valid_agent_id(&id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }
    let path = state
        .config()
        .data_dir
        .join("agents")
        .join(&id)
        .join("avatars")
        .join(format!("{id}.lottie.json"));
    match tokio::fs::read(&path).await {
        Ok(bytes) => Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::NotFound(format!("agent {id} has no avatar")))
        }
        Err(error) => Err(AppError::Agent(format!(
            "failed to read the avatar: {error}"
        ))),
    }
}

pub async fn delete_agent(
    Path(agent_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>> {
    let engine = state.engine()?;
    if !is_valid_agent_id(&agent_id) {
        return Err(AppError::Validation("invalid agent id".to_owned()));
    }

    engine.delete_agent_template(&agent_id).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": agent_id })))
}

/// Map tool IDs to stable section IDs shared with the desktop UI.
fn tool_section_id(tool_id: &str) -> &'static str {
    match tool_id {
        "read" | "write" | "edit" => "fs",
        "bash" => "runtime",
        "web_search" | "web_fetch" => "web",
        "memory_search" | "memory_write" | "knowledge_graph" | "library_search" | "spec" => {
            "memory"
        }
        "sessions_list" | "sessions_history" | "sessions_send" | "sessions_spawn"
        | "session_status" => "sessions",
        "delegate" | "spawn_agents" | "agent_team" | "agent_delete" => "agents",
        "list_skills" | "read_skill" | "create_skill" => "skills",
        "message" | "agent_inbox" => "messaging",
        "cron" | "plan" => "automation",
        _ => "registered",
    }
}

/// Group a flat list of tool records into ordered sections.
fn build_tool_sections(tools: Vec<AgentToolRecord>) -> Vec<AgentToolSection> {
    // Keep this order stable for the desktop UI and other API consumers.
    let section_order: &[(&str, &str)] = &[
        ("fs", "Files"),
        ("runtime", "Runtime"),
        ("web", "Web"),
        ("memory", "Memory"),
        ("sessions", "Sessions"),
        ("agents", "Agents"),
        ("skills", "Skills"),
        ("messaging", "Messaging"),
        ("automation", "Automation"),
        ("registered", "Registered"),
    ];

    let mut buckets: std::collections::HashMap<&str, Vec<AgentToolRecord>> =
        std::collections::HashMap::new();

    for tool in tools {
        let section = tool_section_id(&tool.id);
        buckets.entry(section).or_default().push(tool);
    }

    section_order
        .iter()
        .filter_map(|(id, label)| {
            buckets.remove(*id).map(|tools| AgentToolSection {
                id: (*id).to_owned(),
                label: (*label).to_owned(),
                tools,
            })
        })
        .collect()
}

fn build_runtime_tool_sections(
    registered_tools: Vec<AgentToolRecord>,
    configured_tools: Option<&str>,
) -> Vec<AgentToolSection> {
    let configured_ids = parse_runtime_tool_ids(configured_tools);
    let configured_id_set = configured_ids.iter().cloned().collect::<HashSet<_>>();
    let unrestricted = configured_tools.is_none();
    let mut registered_by_id = std::collections::HashMap::new();
    for mut tool in registered_tools {
        tool.enabled &=
            unrestricted || configured_id_set.contains(&tool.id) || tool.id == "tool_search";
        registered_by_id.entry(tool.id.clone()).or_insert(tool);
    }

    for tool_id in configured_ids {
        registered_by_id
            .entry(tool_id.clone())
            .or_insert_with(|| AgentToolRecord {
                id: tool_id.clone(),
                label: tool_id,
                description: "Configured on this agent but not currently registered in runtime."
                    .to_owned(),
                enabled: false,
                source: "configured".to_owned(),
            });
    }

    let mut tools = registered_by_id.into_values().collect::<Vec<_>>();
    tools.sort_by(|a, b| a.id.cmp(&b.id));
    build_tool_sections(tools)
}

fn parse_configured_tool_ids(configured_tools: Option<&str>) -> Vec<String> {
    parse_configured_ids(configured_tools)
}

fn parse_runtime_tool_ids(configured_tools: Option<&str>) -> Vec<String> {
    let mut ids = parse_configured_tool_ids(configured_tools);
    if configured_tools.is_some() {
        for base_tool in ["delegate", "message"] {
            if !ids.iter().any(|id| id == base_tool) {
                ids.push(base_tool.to_owned());
            }
        }
    }
    ids
}

fn build_runtime_skills(
    available_skills: Vec<AgentSkillRecord>,
    configured_skills: Option<&str>,
) -> Vec<AgentSkillRecord> {
    let configured_names = parse_configured_ids(configured_skills);
    if configured_names.is_empty() {
        return Vec::new();
    }

    let skills_by_name = available_skills
        .into_iter()
        .map(|skill| (skill.name.clone(), skill))
        .collect::<std::collections::HashMap<_, _>>();

    configured_names
        .into_iter()
        .map(|skill_name| {
            skills_by_name
                .get(&skill_name)
                .cloned()
                .unwrap_or(AgentSkillRecord {
                    name: skill_name,
                    description:
                        "Configured on this agent but not currently available in the runtime."
                            .to_owned(),
                    group: "configured".to_owned(),
                    source: "configured".to_owned(),
                    enabled: true,
                })
        })
        .collect()
}

pub(crate) fn parse_configured_ids(configured: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    configured
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
        .filter_map(|tool| {
            if seen.insert(tool.to_owned()) {
                Some(tool.to_owned())
            } else {
                None
            }
        })
        .collect()
}

fn is_valid_agent_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && !id.contains('/') && !id.contains('\\')
}

pub(crate) fn agent_workspace(agents_dir: &FsPath, agent_id: &str) -> String {
    agent_definition_path(agents_dir, agent_id)
        .display()
        .to_string()
}

pub(crate) fn agent_to_list_item(
    agent: rushdino_agent::AgentTemplate,
    workspace: String,
) -> AgentListItem {
    let data_capable = rushdino_agent::teammate_is_data_capable(&agent);
    AgentListItem {
        id: agent.name.clone(),
        name: humanize_agent_name(&agent.name),
        emoji: agent.icon.unwrap_or_else(|| "🤖".to_owned()),
        workspace,
        description: agent.description,
        sandbox_policy: agent.sandbox_policy,
        tools: agent.tools,
        inbox_enabled: agent.inbox_enabled,
        data_capable,
        claim_tags: agent.claim_tags,
        temperament: agent.temperament,
        model_tier: agent.model_tier,
        model: agent.model,
        resolved_model: None,
        model_source: None,
        project_id: None,
        project_name: None,
        team_role: None,
        manager_agent_id: None,
        health: Default::default(),
    }
}

pub(crate) async fn project_owner(
    agent: &mut AgentListItem,
    pool: &sqlx::SqlitePool,
) -> Result<()> {
    let owner: Option<(String,String,String,Option<String>)> = sqlx::query_as("SELECT m.project_id,p.name,m.role,m.manager_agent_id FROM project_team_members m JOIN projects p ON p.id=m.project_id WHERE m.agent_id=?").bind(&agent.id).fetch_optional(pool).await?;
    if let Some((id, name, role, manager)) = owner {
        agent.project_id = Some(id);
        agent.project_name = Some(name);
        agent.team_role = Some(role);
        agent.manager_agent_id = manager;
    }
    Ok(())
}

pub(crate) fn humanize_agent_name(raw: &str) -> String {
    raw.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut title = first.to_uppercase().to_string();
                    title.push_str(chars.as_str());
                    title
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn agent_definition_path(agents_dir: &FsPath, agent_id: &str) -> PathBuf {
    let md_path = agents_dir.join(format!("{agent_id}.md"));
    if md_path.exists() {
        return md_path;
    }

    let toml_path = agents_dir.join(format!("{agent_id}.toml"));
    if toml_path.exists() {
        return toml_path;
    }

    md_path
}

fn is_agent_definition_file(file_name: &str, agent_id: &str) -> bool {
    file_name == format!("{agent_id}.md") || file_name == format!("{agent_id}.toml")
}

fn read_agent_file_record(agents_dir: &std::path::Path, agent_id: &str) -> AgentFileRecord {
    let path = agent_definition_path(agents_dir, agent_id);
    let path_display = path.display().to_string();
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{agent_id}.md"));
    match fs::read_to_string(&path) {
        Ok(content) => {
            let size = fs::metadata(&path)
                .map(|m| format_bytes(m.len()))
                .unwrap_or_else(|_| "-".to_owned());
            let updated_at = fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|modified| DateTime::<Utc>::from(modified).to_rfc3339())
                .unwrap_or_else(|| "-".to_owned());
            AgentFileRecord {
                name: file_name,
                path: path_display,
                size,
                updated_at,
                missing: false,
                content,
            }
        }
        Err(_) => AgentFileRecord {
            name: file_name,
            path: path_display,
            size: "0 B".to_owned(),
            updated_at: "missing".to_owned(),
            missing: true,
            content: String::new(),
        },
    }
}

fn read_workspace_file_record(
    agents_dir: &std::path::Path,
    agent_id: &str,
    file_name: &str,
) -> AgentFileRecord {
    let workspace_dir = agents_dir.join(agent_id);
    let path = workspace_dir.join(file_name);
    let path_display = path.display().to_string();
    match fs::read_to_string(&path) {
        Ok(content) => {
            let size = fs::metadata(&path)
                .map(|m| format_bytes(m.len()))
                .unwrap_or_else(|_| "-".to_owned());
            let updated_at = fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|modified| DateTime::<Utc>::from(modified).to_rfc3339())
                .unwrap_or_else(|| "-".to_owned());
            AgentFileRecord {
                name: file_name.to_owned(),
                path: path_display,
                size,
                updated_at,
                missing: false,
                content,
            }
        }
        Err(_) => AgentFileRecord {
            name: file_name.to_owned(),
            path: path_display,
            size: "0 B".to_owned(),
            updated_at: "missing".to_owned(),
            missing: true,
            content: String::new(),
        },
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_runtime_skills, build_runtime_tool_sections, AgentListItem, AgentSkillRecord,
        AgentToolRecord,
    };
    use rushdino_security::policy::types::{
        AccessMode, BlockBehavior, CredentialProvider, DefaultAction, FilesystemPolicy,
        InferencePolicy, NetworkPolicy, PathRule, ProcessPolicy, SandboxConfig, SandboxPolicy,
    };

    #[test]
    fn agent_list_item_serializes_sandbox_policy_when_present() {
        let item = AgentListItem {
            id: "agent-1".to_owned(),
            name: "Agent 1".to_owned(),
            emoji: "🤖".to_owned(),
            workspace: "/tmp/agent-1".to_owned(),
            description: "test".to_owned(),
            tools: None,
            inbox_enabled: true,
            data_capable: false,
            sandbox_policy: Some(SandboxPolicy {
                version: "1".to_owned(),
                sandbox: SandboxConfig {
                    filesystem: FilesystemPolicy {
                        default: DefaultAction::Deny,
                        allow: vec![PathRule {
                            path: "/tmp".into(),
                            mode: AccessMode::ReadWrite,
                        }],
                        deny: vec!["/etc".into()],
                    },
                    process: ProcessPolicy {
                        allow_privileged: false,
                        max_concurrent: 1,
                        deny_commands: vec!["curl".to_owned()],
                    },
                    network: NetworkPolicy {
                        default: DefaultAction::Deny,
                        on_block: BlockBehavior::Prompt,
                        allow: vec![],
                    },
                    inference: InferencePolicy::default(),
                },
                providers: vec![CredentialProvider {
                    name: "openai".to_owned(),
                    inject: Default::default(),
                }],
            }),
            claim_tags: None,
            temperament: None,
            model_tier: None,
            model: None,
            resolved_model: None,
            model_source: None,
            project_id: None,
            project_name: None,
            team_role: None,
            manager_agent_id: None,
            health: Default::default(),
        };

        let value = serde_json::to_value(item).expect("agent list item should serialize");
        assert!(value.get("sandboxPolicy").is_some());
    }

    #[test]
    fn agent_list_item_does_not_serialize_per_agent_model() {
        let item = AgentListItem {
            id: "agent-1".to_owned(),
            name: "Agent 1".to_owned(),
            emoji: "🤖".to_owned(),
            workspace: "/tmp/agent-1".to_owned(),
            description: "test".to_owned(),
            tools: None,
            inbox_enabled: true,
            data_capable: false,
            sandbox_policy: None,
            claim_tags: None,
            temperament: None,
            model_tier: None,
            model: None,
            resolved_model: None,
            model_source: None,
            project_id: None,
            project_name: None,
            team_role: None,
            manager_agent_id: None,
            health: Default::default(),
        };

        let value = serde_json::to_value(item).expect("agent list item should serialize");
        assert!(value.get("model").is_none());
        assert!(value.get("claimTags").is_none());
        assert!(value.get("claimsTasks").is_none());
        assert_eq!(value["dataCapable"], false);
        assert_eq!(value["inboxEnabled"], true);
    }

    #[test]
    fn runtime_tool_sections_report_effective_tools_and_unavailable_configuration() {
        let sections = build_runtime_tool_sections(
            vec![
                AgentToolRecord {
                    id: "read".to_owned(),
                    label: "read".to_owned(),
                    description: "Read files".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "write".to_owned(),
                    label: "write".to_owned(),
                    description: "Write files".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "bash".to_owned(),
                    label: "bash".to_owned(),
                    description: "Run commands".to_owned(),
                    enabled: false,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "delegate".to_owned(),
                    label: "delegate".to_owned(),
                    description: "Delegate work".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "message".to_owned(),
                    label: "message".to_owned(),
                    description: "Present a message".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "spawn_agents".to_owned(),
                    label: "spawn_agents".to_owned(),
                    description: "Create a teammate".to_owned(),
                    enabled: false,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "agent_team".to_owned(),
                    label: "agent_team".to_owned(),
                    description: "Manage teammates".to_owned(),
                    enabled: false,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "agent_inbox".to_owned(),
                    label: "agent_inbox".to_owned(),
                    description: "Inbox messaging".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "tool_search".to_owned(),
                    label: "tool_search".to_owned(),
                    description: "Discover tools".to_owned(),
                    enabled: true,
                    source: "runtime".to_owned(),
                },
            ],
            Some("read, agent_inbox, bash, spawn_agents, agent_team, missing_tool"),
        );

        let tools = sections
            .into_iter()
            .flat_map(|section| section.tools.into_iter())
            .map(|tool| (tool.id, tool.enabled))
            .collect::<std::collections::HashMap<_, _>>();

        assert_eq!(tools.get("read"), Some(&true));
        assert_eq!(tools.get("write"), Some(&false));
        assert_eq!(tools.get("bash"), Some(&false));
        assert_eq!(tools.get("delegate"), Some(&true));
        assert_eq!(tools.get("message"), Some(&true));
        assert_eq!(tools.get("spawn_agents"), Some(&false));
        assert_eq!(tools.get("agent_team"), Some(&false));
        assert_eq!(tools.get("agent_inbox"), Some(&true));
        assert_eq!(tools.get("tool_search"), Some(&true));
        assert_eq!(tools.get("missing_tool"), Some(&false));
    }

    #[test]
    fn unrestricted_runtime_tool_sections_include_all_available_tools() {
        let sections = build_runtime_tool_sections(
            vec![
                AgentToolRecord {
                    id: "read".to_owned(),
                    label: "read".to_owned(),
                    description: "Read files".to_owned(),
                    enabled: true,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "disabled".to_owned(),
                    label: "disabled".to_owned(),
                    description: "Globally disabled".to_owned(),
                    enabled: false,
                    source: "core".to_owned(),
                },
                AgentToolRecord {
                    id: "tool_search".to_owned(),
                    label: "tool_search".to_owned(),
                    description: "Discover tools".to_owned(),
                    enabled: false,
                    source: "runtime".to_owned(),
                },
            ],
            None,
        );

        let tools = sections
            .into_iter()
            .flat_map(|section| section.tools.into_iter())
            .map(|tool| (tool.id, tool.enabled))
            .collect::<std::collections::HashMap<_, _>>();

        assert_eq!(tools.get("read"), Some(&true));
        assert_eq!(tools.get("disabled"), Some(&false));
        assert_eq!(tools.get("tool_search"), Some(&false));
    }

    #[test]
    fn runtime_tool_sections_apply_base_tools_to_empty_configuration() {
        let sections = build_runtime_tool_sections(
            ["read", "delegate", "message", "tool_search"]
                .into_iter()
                .map(|id| AgentToolRecord {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    description: String::new(),
                    enabled: true,
                    source: "core".to_owned(),
                })
                .collect(),
            Some(""),
        );

        let tools = sections
            .into_iter()
            .flat_map(|section| section.tools.into_iter())
            .map(|tool| (tool.id, tool.enabled))
            .collect::<std::collections::HashMap<_, _>>();

        assert_eq!(tools.get("read"), Some(&false));
        assert_eq!(tools.get("delegate"), Some(&true));
        assert_eq!(tools.get("message"), Some(&true));
        assert_eq!(tools.get("tool_search"), Some(&true));
    }

    #[test]
    fn runtime_skills_only_include_configured_agent_skills() {
        let skills = build_runtime_skills(
            vec![
                AgentSkillRecord {
                    name: "skill-creator".to_owned(),
                    description: "Create skills".to_owned(),
                    group: "built-in".to_owned(),
                    source: "builtin".to_owned(),
                    enabled: true,
                },
                AgentSkillRecord {
                    name: "oracle".to_owned(),
                    description: "Research helper".to_owned(),
                    group: "workspace".to_owned(),
                    source: "workspace".to_owned(),
                    enabled: true,
                },
            ],
            Some("oracle"),
        );

        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "oracle");
    }
}
