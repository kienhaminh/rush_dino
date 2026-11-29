//! The server's owner of the listed Spaces: applies the `[spaces]` switch and offers the
//! query functions, teammates, skills and screens of every Space that is on.

pub mod build;
pub mod design;
pub mod office;
pub mod research;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use rushdino_agent::{AgentEngine, AgentTemplate, Skill, Tool, ToolRegistry};
use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_space::{
    checked_main_tools, checked_screens, checked_skills, checked_teammates, tool_source, Space,
    SpaceLedger, SpaceReader, SpaceScreenSpec,
};
use serde::Serialize;
use serde_json::Value;
use sqlx::SqlitePool;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceBotSummary {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lead: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceView {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub description: String,
    pub installed: bool,
    pub enabled: bool,
    pub screens: Vec<SpaceScreenSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead_bot: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bots: Vec<SpaceBotSummary>,
    /// Why the Space stayed off when `[spaces]` last enabled it.
    pub error: Option<String>,
}

struct VerifiedSpaceAssets {
    tools: Vec<Arc<dyn Tool>>,
    teammates: Vec<AgentTemplate>,
    skills: Vec<Skill>,
    screens: Vec<SpaceScreenSpec>,
}

pub struct SpaceHost {
    ledger: SpaceLedger,
    reader: SpaceReader,
    packages_dir: Option<PathBuf>,
    /// Main's functions of every Space that is on, by id.
    tools: RwLock<BTreeMap<String, Vec<Arc<dyn Tool>>>>,
    /// Space-owned teammates of every Space that is on, by id.
    teammates: RwLock<BTreeMap<String, Vec<AgentTemplate>>>,
    /// Space-bundled skills of every Space that is on, by id.
    skills: RwLock<BTreeMap<String, Vec<Skill>>>,
    /// UI screens of every Space that is on, by id.
    screens: RwLock<BTreeMap<String, Vec<SpaceScreenSpec>>>,
    /// Why each enabled Space stayed off, by id.
    errors: RwLock<BTreeMap<String, String>>,
    /// Server dependencies needed to register per-Space operational tools alongside SQL queries.
    op_tool_context: RwLock<Option<crate::agent_tools::SpaceOpToolContext>>,
    /// Held by every switch, install, and uninstall, so one cannot interleave with the other.
    gate: tokio::sync::Mutex<()>,
}

impl SpaceHost {
    pub async fn new(
        pool: SqlitePool,
        db_path: &Path,
        spaces: Vec<Arc<dyn Space>>,
    ) -> Result<Self> {
        Self::new_with_packages_dir(pool, db_path, spaces, None).await
    }

    pub async fn new_with_packages_dir(
        pool: SqlitePool,
        db_path: &Path,
        spaces: Vec<Arc<dyn Space>>,
        packages_dir: Option<PathBuf>,
    ) -> Result<Self> {
        let ledger = SpaceLedger::new(pool, db_path, spaces).await?;
        let reader = ledger.reader().await?;
        Ok(Self {
            ledger,
            reader,
            packages_dir,
            tools: RwLock::new(BTreeMap::new()),
            teammates: RwLock::new(BTreeMap::new()),
            skills: RwLock::new(BTreeMap::new()),
            screens: RwLock::new(BTreeMap::new()),
            errors: RwLock::new(BTreeMap::new()),
            op_tool_context: RwLock::new(None),
            gate: tokio::sync::Mutex::new(()),
        })
    }

    /// Sets the context used to register per-Space operational tools when Spaces are enabled.
    pub fn set_op_tool_context(&self, ctx: crate::agent_tools::SpaceOpToolContext) {
        *self
            .op_tool_context
            .write()
            .expect("space op_tool_context lock poisoned") = Some(ctx);
    }

    pub fn ledger(&self) -> &SpaceLedger {
        &self.ledger
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.tools
            .read()
            .expect("space tools lock poisoned")
            .contains_key(id)
    }

    /// Clones every teammate provided by the Spaces that are currently on.
    pub fn active_teammates(&self) -> Vec<AgentTemplate> {
        self.teammates
            .read()
            .expect("space teammates lock poisoned")
            .values()
            .flat_map(|items| items.iter().cloned())
            .collect()
    }

    /// Returns the designated Lead bot id for an enabled Space, if it declares one.
    pub fn lead_bot_id(&self, space_id: &str) -> Option<String> {
        self.teammates
            .read()
            .expect("space teammates lock poisoned")
            .get(space_id)
            .and_then(|items| {
                items
                    .iter()
                    .find(|bot| bot.space_lead)
                    .map(|bot| bot.name.clone())
            })
    }

    /// Clones every Space-bundled skill currently on, paired with its Space id.
    pub fn active_skills(&self) -> Vec<(String, Skill)> {
        self.skills
            .read()
            .expect("space skills lock poisoned")
            .iter()
            .flat_map(|(space_id, items)| {
                items
                    .iter()
                    .cloned()
                    .map(move |skill| (space_id.clone(), skill))
            })
            .collect()
    }

    /// Installs or upgrades each Space `enabled` lists, keeps the functions of those that are on,
    /// and publishes them to `registry` when provided. A Space that fails to install or validate
    /// stays off with its error in `status`; the others still apply.
    pub async fn switch(&self, enabled: &[String], registry: Option<&ToolRegistry>) {
        self.switch_inner(enabled, registry, None).await;
    }

    /// Like [`SpaceHost::switch`], also updating Space teammates, skills and prompt cache on a
    /// running [`AgentEngine`].
    pub async fn switch_engine(&self, enabled: &[String], engine: Option<&AgentEngine>) {
        self.switch_inner(enabled, engine.map(|engine| &*engine.tool_registry), engine)
            .await;
    }

    async fn switch_inner(
        &self,
        enabled: &[String],
        registry: Option<&ToolRegistry>,
        engine: Option<&AgentEngine>,
    ) {
        let _gate = self.gate.lock().await;
        let mut on_tools = BTreeMap::new();
        let mut on_teammates = BTreeMap::new();
        let mut on_skills = BTreeMap::new();
        let mut on_screens = BTreeMap::new();
        let mut errors = BTreeMap::new();
        let mut claimed_teammates = HashSet::new();
        let mut claimed_skills = HashSet::new();

        for id in enabled {
            if on_tools.contains_key(id) {
                continue;
            }
            let result = self
                .activate_one(id, &claimed_teammates, &claimed_skills)
                .await;
            match result {
                Ok(assets) => {
                    for teammate in &assets.teammates {
                        claimed_teammates.insert(teammate.name.clone());
                    }
                    for skill in &assets.skills {
                        claimed_skills.insert(skill.name.clone());
                    }
                    on_tools.insert(id.clone(), assets.tools);
                    on_teammates.insert(id.clone(), assets.teammates);
                    on_skills.insert(id.clone(), assets.skills);
                    on_screens.insert(id.clone(), assets.screens);
                }
                Err(error) => {
                    tracing::error!(space = %id, %error, "space stays off");
                    errors.insert(id.clone(), error.to_string());
                }
            }
        }
        *self.tools.write().expect("space tools lock poisoned") = on_tools;
        *self
            .teammates
            .write()
            .expect("space teammates lock poisoned") = on_teammates;
        *self.skills.write().expect("space skills lock poisoned") = on_skills;
        *self.screens.write().expect("space screens lock poisoned") = on_screens;
        *self.errors.write().expect("space errors lock poisoned") = errors;

        if let Some(registry) = registry {
            self.register_into(registry);
        }
        if let Some(engine) = engine {
            self.register_agent_assets(engine);
        }
    }

    async fn activate_one(
        &self,
        id: &str,
        claimed_teammates: &HashSet<String>,
        claimed_skills: &HashSet<String>,
    ) -> Result<VerifiedSpaceAssets> {
        let space = self.ledger.space(id)?.clone();
        self.ledger.install(id).await?;
        let tools = checked_main_tools(space.as_ref(), self.reader.clone())?;
        let teammates = checked_teammates(space.as_ref())?;
        if let Some(collision) = teammates
            .iter()
            .find(|teammate| claimed_teammates.contains(&teammate.name))
        {
            return Err(AppError::Validation(format!(
                "space `{id}` teammate `{}` collides with another enabled Space",
                collision.name
            )));
        }
        let skills = checked_skills(space.as_ref())?;
        if let Some(collision) = skills.iter().find(|skill| {
            claimed_skills.contains(&skill.name) || rushdino_common::skills::is_bundled(&skill.name)
        }) {
            return Err(AppError::Validation(format!(
                "space `{id}` skill `{}` collides with an existing skill",
                collision.name
            )));
        }
        let screens = checked_screens(space.as_ref())?;
        Ok(VerifiedSpaceAssets {
            tools,
            teammates,
            skills,
            screens,
        })
    }

    /// Publishes the functions of the Spaces that are on and removes those of the rest.
    pub fn register_into(&self, registry: &ToolRegistry) {
        let tools = self.tools.read().expect("space tools lock poisoned");
        let op_ctx = self
            .op_tool_context
            .read()
            .expect("space op_tool_context lock poisoned")
            .clone();
        for space in self.ledger.spaces() {
            let source = tool_source(space.id());
            let ops_source = format!("{source}:ops");
            match tools.get(space.id()) {
                Some(on) => {
                    registry.set_external(&source, on.clone());
                    if let Some(ctx) = op_ctx.as_ref() {
                        let ops = crate::agent_tools::build_space_op_tools_for(space.id(), ctx);
                        if ops.is_empty() {
                            registry.remove_external(&ops_source);
                        } else {
                            registry.set_external(&ops_source, ops);
                        }
                    }
                }
                None => {
                    registry.remove_external(&source);
                    registry.remove_external(&ops_source);
                }
            }
        }
    }

    /// Publishes functions, teammates and skills of enabled Spaces into `engine`.
    pub fn register_into_engine(&self, engine: &AgentEngine) {
        self.register_into(&engine.tool_registry);
        self.register_agent_assets(engine);
    }

    fn register_agent_assets(&self, engine: &AgentEngine) {
        let teammates: Vec<AgentTemplate> = self
            .teammates
            .read()
            .expect("space teammates lock poisoned")
            .values()
            .flat_map(|items| items.iter().cloned())
            .collect();
        let skills: Vec<(String, Skill)> = self
            .skills
            .read()
            .expect("space skills lock poisoned")
            .iter()
            .flat_map(|(space_id, items)| {
                items
                    .iter()
                    .cloned()
                    .map(move |skill| (space_id.clone(), skill))
            })
            .collect();
        engine.agent_manager().set_space_teammates(teammates);
        engine.skill_manager().set_space_skills(skills);
    }

    /// Executes one read-only query function of an enabled Space for the operator UI.
    pub async fn query(&self, id: &str, tool_name: &str, args: Value) -> Result<Value> {
        self.ledger.space(id)?;
        let tool = {
            let tools = self.tools.read().expect("space tools lock poisoned");
            let space_tools = tools.get(id).ok_or_else(|| AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_disabled",
                message: format!("space `{id}` is off"),
            })?;
            space_tools
                .iter()
                .find(|tool| tool.name() == tool_name)
                .cloned()
                .ok_or_else(|| {
                    AppError::NotFound(format!("space `{id}` has no query function `{tool_name}`"))
                })?
        };
        let text = tool.execute(args).await?;
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "text": text })))
    }

    pub async fn status(&self) -> Result<Vec<SpaceView>> {
        let on = self
            .tools
            .read()
            .expect("space tools lock poisoned")
            .clone();
        let screens = self
            .screens
            .read()
            .expect("space screens lock poisoned")
            .clone();
        let errors = self
            .errors
            .read()
            .expect("space errors lock poisoned")
            .clone();
        Ok(self
            .ledger
            .status()
            .await?
            .into_iter()
            .map(|status| {
                let mut bots: Vec<SpaceBotSummary> = self
                    .ledger
                    .space(&status.id)
                    .map(|space| {
                        let starters = space.starter_bots();
                        let specs = if starters.is_empty() {
                            space.teammates()
                        } else {
                            starters
                        };
                        specs
                            .into_iter()
                            .map(|spec| SpaceBotSummary {
                                name: spec
                                    .display_name
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|n| !n.is_empty())
                                    .unwrap_or(&spec.name)
                                    .to_owned(),
                                id: spec.name,
                                lead: spec.lead,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                bots.sort_by(|a, b| b.lead.cmp(&a.lead).then_with(|| a.name.cmp(&b.name)));
                let lead_bot = bots.iter().find(|b| b.lead).map(|b| b.id.clone());
                SpaceView {
                    enabled: on.contains_key(&status.id),
                    screens: screens.get(&status.id).cloned().unwrap_or_default(),
                    lead_bot,
                    bots,
                    error: errors.get(&status.id).cloned(),
                    id: status.id,
                    version: status.version,
                    description: status.description,
                    installed: status.installed,
                }
            })
            .collect())
    }

    /// Installs a standalone Space package from a local directory or git URL into `packages_dir`
    /// and registers it in the live ledger.
    pub async fn install_package(&self, source: &str) -> Result<String> {
        let _gate = self.gate.lock().await;
        let dir = self.packages_dir.as_deref().ok_or_else(|| {
            AppError::Validation("this server is not configured with a spaces package directory".into())
        })?;
        let (pkg, _pkg_dir) = rushdino_space::install_package_from_source(source, dir).await?;
        let id = pkg.id().to_owned();
        if let Err(err) = self.ledger.register(Arc::new(pkg)).await {
            let _ = rushdino_space::remove_package_dir(dir, &id);
            return Err(err);
        }
        Ok(id)
    }

    /// Drops everything the Space created (when installed in SQLite) and removes its package folder
    /// if it was installed as a standalone module. Refused while the Space is on.
    pub async fn uninstall(&self, id: &str) -> Result<Option<PathBuf>> {
        let _gate = self.gate.lock().await;
        if self
            .tools
            .read()
            .expect("space tools lock poisoned")
            .contains_key(id)
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_enabled",
                message: format!("switch space `{id}` off in [spaces] before uninstalling it"),
            });
        }
        let backup = if self.ledger.is_installed(id).await? {
            Some(self.ledger.uninstall(id).await?)
        } else {
            self.ledger.space(id)?;
            None
        };
        if let Some(dir) = self.packages_dir.as_deref() {
            if rushdino_space::remove_package_dir(dir, id)? {
                self.ledger.unregister(id);
                self.errors
                    .write()
                    .expect("space errors lock poisoned")
                    .remove(id);
                return Ok(backup);
            }
        }
        if backup.is_none() {
            return Err(AppError::NotFound(format!("space `{id}` is not installed")));
        }
        Ok(backup)
    }
}

#[allow(dead_code)]
fn assert_send(host: &SpaceHost) {
    fn is_send<T: Send>(_: T) {}
    is_send(host.switch(&[], None));
    is_send(host.switch_engine(&[], None));
    is_send(host.query("", "", Value::Null));
    is_send(host.install_package(""));
    is_send(host.uninstall(""));
    is_send(host.status());
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
