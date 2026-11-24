use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use serde::{Deserialize, Serialize};

use rushdino_common::{error::RefusalKind, models::DESKTOP_CONVERSATION_ID, AppError, Result};

/// A teammate's behavioral autonomy tier, bounded by and never widening the install-wide Security level.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OversightLevel {
    HandOver,
    #[default]
    Review,
    Approve,
}

impl OversightLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HandOver => "hand_over",
            Self::Review => "review",
            Self::Approve => "approve",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hand_over" | "hand-over" => Some(Self::HandOver),
            "review" => Some(Self::Review),
            "approve" => Some(Self::Approve),
            _ => None,
        }
    }

    pub fn strictness_rank(self) -> u8 {
        match self {
            Self::HandOver => 0,
            Self::Review => 1,
            Self::Approve => 2,
        }
    }

    pub fn is_stricter_or_equal(self, baseline: Self) -> bool {
        self.strictness_rank() >= baseline.strictness_rank()
    }
}

/// Represents a named agent template stored as a TOML or Markdown file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentTemplate {
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    pub icon: Option<String>,
    /// Informational list of tools available to this agent (e.g. "shell,web_search").
    #[serde(default)]
    pub tools: Option<String>,
    /// Informational list of skills available to this agent (e.g. "writing").
    #[serde(default)]
    pub skills: Option<String>,
    /// UI hint — a hex color or named color string for the agent's visual identity.
    #[serde(default)]
    pub color: Option<String>,
    /// Optional model identifier (e.g. "gpt-4o", "claude-sonnet-4-20250514"). When set,
    /// overrides the chat model choice for this agent's requests.
    #[serde(default)]
    pub model: Option<String>,
    /// How much capability this agent's work needs: "fast", "balanced" or "deep". It resolves to a
    /// concrete model of the active provider profile when a turn starts. A pinned `model` wins
    /// over it; with neither, the agent uses the chat model.
    #[serde(default)]
    pub model_tier: Option<String>,
    /// Whether this agent should auto-consume inter-agent inbox messages.
    #[serde(default)]
    pub inbox_enabled: bool,
    /// Informational list of claim tags (e.g. "data, analytics, statistics").
    #[serde(default)]
    pub claim_tags: Option<String>,
    /// The personality assigned to this agent for life: a primary trait such as "eager" or
    /// "khó tính", optionally followed by a secondary trait after a comma. Agents created
    /// before temperaments existed have none until one is assigned.
    #[serde(default)]
    pub temperament: Option<String>,
    /// What this teammate owns (deliverables and definition of done).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversight: Option<OversightLevel>,
    /// Required proof of work before reporting completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
    /// Space id that owns this teammate while that Space is enabled; `None` for operator-created teammates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    /// Optional sandbox policy loaded from `{agents_dir}/{name}/sandbox.yaml`.
    /// Present only when the file exists; absent for agents without a sandbox config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<rushdino_security::policy::types::SandboxPolicy>,
}

/// Parses an agent template from Markdown front-matter format.
///
/// Expected format:
/// ```text
/// ---
/// name: my-agent
/// description: Does things
/// icon: 🤖
/// ---
///
/// System prompt body here.
/// ```
///
/// Returns `None` if:
/// - The content does not start with `---\n`
/// - The `name` field is missing from the front-matter
pub fn parse_agent_markdown(content: &str) -> Option<AgentTemplate> {
    if !content.starts_with("---\n") {
        return None;
    }

    // Skip the opening `---`
    let after_open = &content[4..];

    // Find the closing `---`
    let close_marker = after_open.find("\n---")?;
    let front_matter = &after_open[..close_marker];
    // Everything after `\n---` (skip the `\n---` itself, then optional newline)
    let body_start = close_marker + 4; // len("\n---") == 4
    let body_raw = &after_open[body_start..];
    let system_prompt = body_raw.trim().to_owned();

    // Parse key: value pairs from front-matter
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut tools: Option<String> = None;
    let mut skills: Option<String> = None;
    let mut color: Option<String> = None;
    let mut model: Option<String> = None;
    let mut model_tier: Option<String> = None;
    let mut inbox_enabled: Option<bool> = None;
    let mut claim_tags: Option<String> = None;
    let mut temperament: Option<String> = None;
    let mut owns: Option<String> = None;
    let mut anti_jobs: Option<String> = None;
    let mut oversight: Option<OversightLevel> = None;
    let mut proof_requirements: Option<String> = None;

    for line in front_matter.lines() {
        if let Some(colon_pos) = line.find(':') {
            let key = line[..colon_pos].trim();
            let value = line[colon_pos + 1..].trim().to_owned();
            match key {
                "name" => name = Some(value),
                "description" => description = Some(value),
                "icon" => icon = Some(value),
                "tools" => tools = Some(value),
                "skills" => skills = Some(value),
                "color" => color = Some(value),
                "model" => model = Some(value),
                "model_tier" => model_tier = Some(value).filter(|v| !v.is_empty()),
                "inbox_enabled" => inbox_enabled = Some(value == "true"),
                "claim_tags" => claim_tags = Some(value),
                "temperament" => temperament = Some(value).filter(|v| !v.is_empty()),
                "owns" => owns = Some(value).filter(|v| !v.is_empty()),
                "anti_jobs" => anti_jobs = Some(value).filter(|v| !v.is_empty()),
                "oversight" => oversight = OversightLevel::parse(&value),
                "proof_requirements" => {
                    proof_requirements = Some(value).filter(|v| !v.is_empty());
                }
                _ => {}
            }
        }
    }

    let name = name?; // name is required

    let template = AgentTemplate {
        name,
        description: description.unwrap_or_default(),
        system_prompt,
        icon,
        tools,
        skills,
        color,
        model,
        model_tier,
        inbox_enabled: inbox_enabled.unwrap_or(true),
        claim_tags,
        temperament,
        owns,
        anti_jobs,
        oversight,
        proof_requirements,
        space_owner: None,
        // sandbox_policy is populated by AgentManager::get/list after parsing.
        sandbox_policy: None,
    };
    Some(template)
}

/// Manages agent templates stored as Markdown or TOML files in a directory, plus transient
/// teammates contributed by currently enabled Spaces.
#[derive(Clone)]
pub struct AgentManager {
    agents_dir: PathBuf,
    space_teammates: Arc<RwLock<Vec<AgentTemplate>>>,
}

impl AgentManager {
    pub fn new(agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            space_teammates: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn set_space_teammates(&self, templates: Vec<AgentTemplate>) {
        *self
            .space_teammates
            .write()
            .expect("space teammates lock poisoned") = templates;
    }

    pub fn agents_dir(&self) -> &Path {
        &self.agents_dir
    }

    /// Rejects names that could escape the agents directory via path traversal,
    /// or whose conversation id (lowercased, spaces to dashes) would collide
    /// with the operator's desktop conversation.
    fn validate_name(name: &str) -> Result<()> {
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
            return Err(AppError::Validation(format!(
                "invalid agent name: {name:?}"
            )));
        }
        let normalized = name.to_lowercase().replace(' ', "-");
        if normalized == DESKTOP_CONVERSATION_ID || normalized == "main" {
            return Err(AppError::Validation(format!(
                "agent name {name:?} is reserved for the desktop conversation"
            )));
        }
        Ok(())
    }

    /// Reads an agent template by name — tries `.md` first, falls back to `.toml`.
    /// Returns None if neither file exists, the name is invalid, or parsing fails.
    /// Also probes `{agents_dir}/{name}/sandbox.yaml` and attaches the policy when found.
    pub fn get(&self, name: &str) -> Option<AgentTemplate> {
        Self::validate_name(name).ok()?;

        // Try .md first
        let md_path = self.agents_dir.join(format!("{name}.md"));
        let mut template = if md_path.exists() {
            let content = fs::read_to_string(md_path).ok()?;
            parse_agent_markdown(&content)?
        } else {
            // Fall back to .toml
            let toml_path = self.agents_dir.join(format!("{name}.toml"));
            if toml_path.exists() {
                let content = fs::read_to_string(toml_path).ok()?;
                let mut parsed: AgentTemplate = toml::from_str(&content).ok()?;
                parsed.space_owner = None;
                parsed
            } else {
                self.space_teammates
                    .read()
                    .expect("space teammates lock poisoned")
                    .iter()
                    .find(|template| template.name == name)
                    .cloned()?
            }
        };

        // Attach sandbox policy if a per-agent sandbox.yaml exists.
        template.sandbox_policy =
            rushdino_security::policy::types::SandboxPolicy::load_for_agent(&self.agents_dir, name)
                .ok()
                .flatten();

        Some(template)
    }

    /// Reads all `.md` and `.toml` agent files in the agents directory, skipping invalid ones.
    /// When both a `.md` and `.toml` exist for the same agent name, `.md` wins.
    /// Returns an empty vec if the directory is missing — this is not an error.
    pub fn list(&self) -> Vec<AgentTemplate> {
        let mut entries: Vec<(bool, AgentTemplate)> = Vec::new();
        if let Ok(read_dir) = fs::read_dir(&self.agents_dir) {
            // Collect (is_md, template) tuples — md entries sort before toml entries
            for entry in read_dir.flatten() {
                let path = entry.path();
                match path.extension().and_then(|x| x.to_str()) {
                    Some("md") => {
                        let Ok(content) = fs::read_to_string(&path) else {
                            continue;
                        };
                        if let Some(mut template) = parse_agent_markdown(&content) {
                            // Attach sandbox policy if a per-agent sandbox.yaml exists.
                            template.sandbox_policy =
                                rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                                    &self.agents_dir,
                                    &template.name,
                                )
                                .ok()
                                .flatten();
                            entries.push((true, template));
                        }
                    }
                    Some("toml") => {
                        let Ok(content) = fs::read_to_string(&path) else {
                            continue;
                        };
                        if let Ok(mut template) = toml::from_str::<AgentTemplate>(&content) {
                            template.space_owner = None;
                            // Attach sandbox policy if a per-agent sandbox.yaml exists.
                            template.sandbox_policy =
                                rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                                    &self.agents_dir,
                                    &template.name,
                                )
                                .ok()
                                .flatten();
                            entries.push((false, template));
                        }
                    }
                    _ => {}
                }
            }
        }

        // Sort so .md entries come first (is_md = true → sorts before false)
        entries.sort_by(|(a_is_md, _), (b_is_md, _)| b_is_md.cmp(a_is_md));

        // Dedup by name — keep first occurrence (.md wins, disk wins over Space)
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut out: Vec<AgentTemplate> = entries
            .into_iter()
            .filter_map(|(_, template)| {
                if seen_names.insert(template.name.clone()) {
                    Some(template)
                } else {
                    None
                }
            })
            .collect();

        let space_teammates = self
            .space_teammates
            .read()
            .expect("space teammates lock poisoned")
            .clone();
        for mut template in space_teammates {
            if seen_names.insert(template.name.clone()) {
                template.sandbox_policy =
                    rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                        &self.agents_dir,
                        &template.name,
                    )
                    .ok()
                    .flatten();
                out.push(template);
            }
        }
        out
    }

    /// Writes an agent template to `{agents_dir}/{template.name}.md` in front-matter format.
    /// Creates the directory if it does not already exist.
    /// Returns the path where the file was written.
    pub fn save(&self, template: &AgentTemplate) -> Result<PathBuf> {
        Self::validate_name(&template.name)?;
        if template.space_owner.is_some()
            || self
                .get(&template.name)
                .is_some_and(|existing| existing.space_owner.is_some())
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "teammate `{}` is owned by a Space and cannot be overwritten",
                    template.name
                ),
            });
        }
        fs::create_dir_all(&self.agents_dir)?;
        let path = self.agents_dir.join(format!("{}.md", template.name));

        let mut content = String::from("---\n");
        content.push_str(&format!("name: {}\n", template.name));
        content.push_str(&format!("description: {}\n", template.description));
        if let Some(icon) = &template.icon {
            content.push_str(&format!("icon: {}\n", icon));
        }
        if let Some(tools) = &template.tools {
            content.push_str(&format!("tools: {}\n", tools));
        }
        if let Some(skills) = &template.skills {
            content.push_str(&format!("skills: {}\n", skills));
        }
        if let Some(color) = &template.color {
            content.push_str(&format!("color: {}\n", color));
        }
        if let Some(model) = &template.model {
            content.push_str(&format!("model: {}\n", model));
        }
        if let Some(model_tier) = &template.model_tier {
            content.push_str(&format!("model_tier: {}\n", model_tier));
        }
        if template.inbox_enabled {
            content.push_str("inbox_enabled: true\n");
        }
        if let Some(claim_tags) = &template.claim_tags {
            content.push_str(&format!("claim_tags: {}\n", claim_tags));
        }
        if let Some(temperament) = &template.temperament {
            content.push_str(&format!("temperament: {}\n", temperament));
        }
        if let Some(owns) = &template.owns {
            content.push_str(&format!("owns: {}\n", owns));
        }
        if let Some(anti_jobs) = &template.anti_jobs {
            content.push_str(&format!("anti_jobs: {}\n", anti_jobs));
        }
        if let Some(oversight) = template.oversight {
            content.push_str(&format!("oversight: {}\n", oversight.as_str()));
        }
        if let Some(proof_requirements) = &template.proof_requirements {
            content.push_str(&format!("proof_requirements: {}\n", proof_requirements));
        }
        content.push_str("---\n\n");
        content.push_str(&template.system_prompt);

        fs::write(&path, content)?;
        Ok(path)
    }

    /// Deletes both `.md` and `.toml` files for the given agent name, plus any workspace directory.
    pub fn delete(&self, name: &str) -> Result<()> {
        Self::validate_name(name)?;
        if let Some(owner) = self.get(name).and_then(|template| template.space_owner) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "teammate `{name}` is owned by space `{owner}` and cannot be deleted"
                ),
            });
        }

        let md_path = self.agents_dir.join(format!("{name}.md"));
        if md_path.exists() {
            fs::remove_file(&md_path)?;
        }

        let toml_path = self.agents_dir.join(format!("{name}.toml"));
        if toml_path.exists() {
            fs::remove_file(&toml_path)?;
        }

        let workspace_dir = self.agents_dir.join(name);
        if workspace_dir.exists() {
            fs::remove_dir_all(&workspace_dir)?;
        }

        Ok(())
    }
}
