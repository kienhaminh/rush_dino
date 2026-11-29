//! The Space contract: what a Space module declares, and the core's ledger that installs,
//! upgrades and uninstalls it so the schema returns to what it was before.

use std::{borrow::Cow, collections::HashSet, sync::Arc};

use rushdino_agent::{tool_registry::Tool, AgentTemplate, OversightLevel, Skill};
use rushdino_common::{models::DESKTOP_CONVERSATION_ID, skill_format, AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

mod ledger;
pub mod package;

pub use ledger::{SpaceLedger, SpaceStatus};
pub use package::{
    bundled_space_catalog, install_package_from_source, load_package, load_packages_from_dir,
    remove_package_dir, sync_bundled_space_packages, BundledSpaceSpec, FolderSpace,
    SpaceManifest, SpaceQueryParamSpec, SpaceQuerySpec,
};

/// Most query functions one Space may give Main; each one is sent on every Main request.
pub const MAX_MAIN_TOOLS: usize = 8;

/// One schema step a Space ships. Versions increase; a recorded one never changes.
#[derive(Debug, Clone)]
pub struct SpaceMigration {
    pub version: i64,
    pub description: Cow<'static, str>,
    pub sql: Cow<'static, str>,
}

impl SpaceMigration {
    pub const fn static_new(
        version: i64,
        description: &'static str,
        sql: &'static str,
    ) -> Self {
        Self {
            version,
            description: Cow::Borrowed(description),
            sql: Cow::Borrowed(sql),
        }
    }

    pub fn owned(version: i64, description: String, sql: String) -> Self {
        Self {
            version,
            description: Cow::Owned(description),
            sql: Cow::Owned(sql),
        }
    }
}

/// A Space-owned teammate definition that joins the live team while the Space is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceTeammateSpec {
    pub name: String,
    pub display_name: Option<String>,
    pub description: String,
    pub system_prompt: String,
    pub rules: Option<String>,
    pub lead: bool,
    pub icon: Option<String>,
    pub tools: Option<String>,
    pub skills: Option<String>,
    pub color: Option<String>,
    pub model_tier: Option<String>,
    pub inbox_enabled: bool,
    pub claim_tags: Option<String>,
    pub temperament: Option<String>,
    pub owns: Option<String>,
    pub anti_jobs: Option<String>,
    pub oversight: Option<OversightLevel>,
    pub proof_requirements: Option<String>,
}

impl Default for SpaceTeammateSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            display_name: None,
            description: String::new(),
            system_prompt: String::new(),
            rules: None,
            lead: false,
            icon: None,
            tools: None,
            skills: None,
            color: None,
            model_tier: None,
            inbox_enabled: true,
            claim_tags: None,
            temperament: None,
            owns: None,
            anti_jobs: None,
            oversight: None,
            proof_requirements: None,
        }
    }
}

impl SpaceTeammateSpec {
    fn build_agent_template(&self, space_id: &str, space_owner: Option<String>) -> AgentTemplate {
        AgentTemplate {
            name: self.name.clone(),
            display_name: self.display_name.clone(),
            description: self.description.clone(),
            system_prompt: self.system_prompt.clone(),
            rules: self.rules.clone(),
            icon: self.icon.clone(),
            tools: self.tools.clone(),
            skills: self.skills.clone(),
            color: self.color.clone(),
            avatar: None,
            profile_id: None,
            model: None,
            model_tier: self.model_tier.clone(),
            effort: None,
            inbox_enabled: self.inbox_enabled,
            claim_tags: self.claim_tags.clone(),
            temperament: self.temperament.clone(),
            owns: self.owns.clone(),
            anti_jobs: self.anti_jobs.clone(),
            oversight: self.oversight,
            proof_requirements: self.proof_requirements.clone(),
            space_owner,
            space_id: Some(space_id.to_owned()),
            space_lead: self.lead,
            sandbox_policy: None,
        }
    }

    pub fn to_agent_template(&self, space_id: &str) -> AgentTemplate {
        self.build_agent_template(space_id, Some(space_id.to_owned()))
    }

    /// Converts this spec into an ordinary editable DB bot attached to `space_id` (`space_owner: None`).
    pub fn to_starter_agent_template(&self, space_id: &str) -> AgentTemplate {
        self.build_agent_template(space_id, None)
    }
}

/// A Space-bundled skill that joins the live skill catalog while the Space is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSkillSpec {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}

impl SpaceSkillSpec {
    pub fn to_skill(&self) -> Skill {
        Skill {
            name: self.name.clone(),
            description: self.description.clone(),
            instructions: self.instructions.clone(),
            tools: self.tools.clone(),
            metadata: Default::default(),
            license: None,
            compatibility: None,
        }
    }
}

/// A navigation screen exposed by an enabled Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceScreenSpec {
    pub id: String,
    pub label: String,
    pub route: String,
    pub icon: String,
}

/// A module that plugs into the core. The core never imports one; only a binary lists them.
pub trait Space: Send + Sync {
    /// Lowercase letters and digits, starting with a letter; every object it creates is named `<id>_…`.
    fn id(&self) -> &str;
    /// Optional package version shown in the UI and CLI.
    fn version(&self) -> Option<&str> {
        None
    }
    fn description(&self) -> &str;
    fn migrations(&self) -> &[SpaceMigration];
    /// Read-only functions Main may call while the Space is on, named `<id>_<name>`.
    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>>;
    /// Space-owned teammates active while the Space is on.
    fn teammates(&self) -> Vec<SpaceTeammateSpec> {
        Vec::new()
    }
    /// Starter bots seeded once into SQLite `bots` when the Space package is installed.
    fn starter_bots(&self) -> Vec<SpaceTeammateSpec> {
        Vec::new()
    }
    /// Space-bundled skills active while the Space is on.
    fn skills(&self) -> Vec<SpaceSkillSpec> {
        Vec::new()
    }
    /// UI screens registered while the Space is on.
    fn screens(&self) -> Vec<SpaceScreenSpec> {
        Vec::new()
    }
}

/// A read-only connection to the operator database, handed to a Space's query functions.
#[derive(Clone)]
pub struct SpaceReader {
    pool: SqlitePool,
}

impl SpaceReader {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The pool behind this handle; every connection in it is opened read-only.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

/// The tool source name under which a Space's functions are registered.
pub fn tool_source(id: &str) -> String {
    format!("{}{id}", rushdino_agent::tool_registry::SPACE_SOURCE_PREFIX)
}

pub(crate) fn validate_id(id: &str) -> Result<()> {
    let mut chars = id.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(AppError::Validation(format!(
            "space id `{id}` must be lowercase letters and digits starting with a letter"
        )))
    }
}

/// The functions `space` offers Main, refused whole when one breaks the naming or count rule.
pub fn checked_main_tools(space: &dyn Space, reader: SpaceReader) -> Result<Vec<Arc<dyn Tool>>> {
    let tools = space.main_tools(reader);
    if tools.len() > MAX_MAIN_TOOLS {
        return Err(AppError::Validation(format!(
            "space `{}` offers {} functions to Main; the limit is {MAX_MAIN_TOOLS}",
            space.id(),
            tools.len()
        )));
    }
    let prefix = format!("{}_", space.id());
    if let Some(tool) = tools.iter().find(|tool| !tool.name().starts_with(&prefix)) {
        return Err(AppError::Validation(format!(
            "space `{}` function `{}` must be named `{prefix}…`",
            space.id(),
            tool.name()
        )));
    }
    Ok(tools)
}

fn validate_bot_specs(id: &str, specs: Vec<SpaceTeammateSpec>) -> Result<Vec<SpaceTeammateSpec>> {
    let mut seen = HashSet::new();
    let mut seen_lead = false;
    for spec in &specs {
        let name = spec.name.as_str();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
            return Err(AppError::Validation(format!(
                "space `{id}` teammate `{name}` has an invalid name"
            )));
        }
        let normalized = name.to_lowercase().replace(' ', "-");
        if normalized == DESKTOP_CONVERSATION_ID || normalized == "main" {
            return Err(AppError::Validation(format!(
                "space `{id}` teammate `{name}` uses a reserved name"
            )));
        }
        if spec.description.trim().is_empty() {
            return Err(AppError::Validation(format!(
                "space `{id}` teammate `{name}` must have a non-empty description"
            )));
        }
        if spec.system_prompt.trim().is_empty() {
            return Err(AppError::Validation(format!(
                "space `{id}` teammate `{name}` must have a non-empty system_prompt"
            )));
        }
        if !seen.insert(spec.name.clone()) {
            return Err(AppError::Validation(format!(
                "space `{id}` declares teammate `{name}` twice"
            )));
        }
        if spec.lead {
            if seen_lead {
                return Err(AppError::Validation(format!(
                    "space `{id}` declares more than one lead bot"
                )));
            }
            seen_lead = true;
        }
    }
    Ok(specs)
}

/// The teammates `space` declares, validated and tagged with `space_owner`.
pub fn checked_teammates(space: &dyn Space) -> Result<Vec<AgentTemplate>> {
    let id = space.id();
    Ok(validate_bot_specs(id, space.teammates())?
        .into_iter()
        .map(|spec| spec.to_agent_template(id))
        .collect())
}

/// Starter bots `space` declares, validated and converted to ordinary DB bot templates (`space_owner: None`).
pub fn checked_starter_bots(space: &dyn Space) -> Result<Vec<AgentTemplate>> {
    let id = space.id();
    Ok(validate_bot_specs(id, space.starter_bots())?
        .into_iter()
        .map(|spec| spec.to_starter_agent_template(id))
        .collect())
}

/// The skills `space` bundles, validated against the Agent Skills naming/description rules.
pub fn checked_skills(space: &dyn Space) -> Result<Vec<Skill>> {
    let id = space.id();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for spec in space.skills() {
        skill_format::validate_name(&spec.name)?;
        let desc = spec.description.trim();
        if desc.is_empty() || desc.chars().count() > 1024 {
            return Err(AppError::Validation(format!(
                "space `{id}` skill `{}` description must be 1-1024 characters",
                spec.name
            )));
        }
        if !seen.insert(spec.name.clone()) {
            return Err(AppError::Validation(format!(
                "space `{id}` declares skill `{}` twice",
                spec.name
            )));
        }
        out.push(spec.to_skill());
    }
    Ok(out)
}

/// The screens `space` exposes, validated for non-empty fields and `/spaces/` routes.
pub fn checked_screens(space: &dyn Space) -> Result<Vec<SpaceScreenSpec>> {
    let id = space.id();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for screen in space.screens() {
        if screen.id.trim().is_empty() || screen.label.trim().is_empty() {
            return Err(AppError::Validation(format!(
                "space `{id}` screen must have non-empty id and label"
            )));
        }
        if !screen.route.starts_with("/spaces/") {
            return Err(AppError::Validation(format!(
                "space `{id}` screen `{}` route `{}` must start with `/spaces/`",
                screen.id, screen.route
            )));
        }
        if !seen.insert(screen.id.clone()) {
            return Err(AppError::Validation(format!(
                "space `{id}` declares screen `{}` twice",
                screen.id
            )));
        }
        out.push(screen);
    }
    Ok(out)
}
