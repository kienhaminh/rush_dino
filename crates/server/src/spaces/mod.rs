//! The server's owner of the listed Spaces: applies the `[spaces]` switch and offers the
//! query functions, teammates, skills and screens of every Space that is on.

pub mod build;
pub mod design;
mod module;
pub mod office;
pub mod project_source;
pub mod research;
pub(crate) mod shared;

pub use module::{SpaceModule, SpaceRuntimeCtx};
pub(crate) use shared::{
    active_runs_map_from,
    git::{
        current_git_branch, current_git_branch_async, git_repo_toplevel, is_git_dir,
        safe_git_command, SAFE_GIT_BASE_ARGS, SAFE_GIT_ENV_REMOVALS,
    },
    is_active_run, now_iso,
    safe_fs::{open_regular_file, open_verified_file_inside},
    slugify,
};
#[cfg(test)]
pub(crate) use shared::safe_fs::opened_inside;

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use rushdino_agent::{AgentEngine, Skill, Tool, ToolRegistry};
use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_space::{
    checked_main_tools, checked_screens, checked_skills, tool_source, Space, SpaceLedger,
    SpaceReader, SpaceScreenSpec,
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
    skills: Vec<Skill>,
    screens: Vec<SpaceScreenSpec>,
}

#[derive(Default)]
struct ActiveSpaceState {
    /// Main's functions of every Space that is on, by id.
    tools: BTreeMap<String, Vec<Arc<dyn Tool>>>,
    /// Space-bundled skills of every Space that is on, by id.
    skills: BTreeMap<String, Vec<Skill>>,
    /// UI screens of every Space that is on, by id.
    screens: BTreeMap<String, Vec<SpaceScreenSpec>>,
    /// Why each enabled Space stayed off, by id.
    errors: BTreeMap<String, String>,
}

pub struct SpaceHost {
    ledger: SpaceLedger,
    reader: SpaceReader,
    packages_dir: Option<PathBuf>,
    state: RwLock<ActiveSpaceState>,
    /// Server dependencies needed to register per-Space operational tools alongside SQL queries.
    runtime_ctx: OnceLock<SpaceRuntimeCtx>,
    /// Built-in server-side Space modules, fixed at startup.
    modules: BTreeMap<String, Arc<dyn SpaceModule>>,
    /// Held by every switch, install, and uninstall, so one cannot interleave with the other.
    gate: tokio::sync::Mutex<()>,
}

impl SpaceHost {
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
            state: RwLock::new(ActiveSpaceState::default()),
            runtime_ctx: OnceLock::new(),
            modules: module::builtin_modules(),
            gate: tokio::sync::Mutex::new(()),
        })
    }

    fn read_state(&self) -> RwLockReadGuard<'_, ActiveSpaceState> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write_state(&self) -> RwLockWriteGuard<'_, ActiveSpaceState> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Sets the runtime context used to instantiate per-Space operational tools when enabled.
    pub fn set_runtime_ctx(&self, ctx: SpaceRuntimeCtx) {
        if self.runtime_ctx.set(ctx).is_err() {
            tracing::warn!("space runtime_ctx was already set; keeping the first context");
        }
    }

    fn module_for(&self, id: &str) -> Option<&Arc<dyn SpaceModule>> {
        self.modules.get(id)
    }

    pub fn ledger(&self) -> &SpaceLedger {
        &self.ledger
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.read_state().tools.contains_key(id)
    }

    pub fn require_enabled(&self, id: &str) -> Result<()> {
        if !self.is_enabled(id) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_disabled",
                message: format!("space `{id}` is off"),
            });
        }
        Ok(())
    }

    /// Clones every Space-bundled skill currently on, paired with its Space id.
    pub fn active_skills(&self) -> Vec<(String, Skill)> {
        self.read_state()
            .skills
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
        let mut on_skills = BTreeMap::new();
        let mut on_screens = BTreeMap::new();
        let mut errors = BTreeMap::new();
        let mut claimed_skills = HashSet::new();

        for id in enabled {
            if on_tools.contains_key(id) {
                continue;
            }
            let result = self.activate_one(id, &claimed_skills).await;
            match result {
                Ok(assets) => {
                    for skill in &assets.skills {
                        claimed_skills.insert(skill.name.clone());
                    }
                    on_tools.insert(id.clone(), assets.tools);
                    on_skills.insert(id.clone(), assets.skills);
                    on_screens.insert(id.clone(), assets.screens);
                }
                Err(error) => {
                    tracing::error!(space = %id, %error, "space stays off");
                    errors.insert(id.clone(), error.to_string());
                }
            }
        }
        *self.write_state() = ActiveSpaceState {
            tools: on_tools,
            skills: on_skills,
            screens: on_screens,
            errors,
        };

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
        claimed_skills: &HashSet<String>,
    ) -> Result<VerifiedSpaceAssets> {
        let space = self.ledger.space(id)?.clone();
        self.ledger.install(id).await?;
        let tools = checked_main_tools(space.as_ref(), self.reader.clone())?;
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
            skills,
            screens,
        })
    }

    /// Publishes the functions of the Spaces that are on and removes those of the rest.
    pub fn register_into(&self, registry: &ToolRegistry) {
        let tools = self.read_state().tools.clone();
        let runtime_ctx = self.runtime_ctx.get();
        for space in self.ledger.spaces() {
            let source = tool_source(space.id());
            match tools.get(space.id()) {
                Some(on) => {
                    let mut combined = on.clone();
                    if let Some(ctx) = runtime_ctx {
                        if let Some(module) = self.module_for(space.id()) {
                            combined.extend(module.op_tools(ctx));
                        }
                    }
                    registry.replace_source(source, combined);
                }
                None => {
                    registry.remove_source(&source);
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
        let state = self.read_state();
        let skills: Vec<(String, Skill)> = state
            .skills
            .iter()
            .flat_map(|(space_id, items)| {
                items
                    .iter()
                    .cloned()
                    .map(move |skill| (space_id.clone(), skill))
            })
            .collect();
        drop(state);
        engine.skill_manager().set_space_skills(skills);
    }

    /// Executes one read-only query function of an enabled Space for the operator UI.
    pub async fn query(&self, id: &str, tool_name: &str, args: Value) -> Result<Value> {
        self.ledger.space(id)?;
        let tool = {
            let state = self.read_state();
            let space_tools = state.tools.get(id).ok_or_else(|| AppError::Refused {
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
        let (on_ids, screens, errors) = {
            let state = self.read_state();
            (
                state.tools.keys().cloned().collect::<HashSet<String>>(),
                state.screens.clone(),
                state.errors.clone(),
            )
        };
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
                        space
                            .starter_bots()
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
                    enabled: on_ids.contains(&status.id),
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
        if self.read_state().tools.contains_key(id) {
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
                self.write_state().errors.remove(id);
                return Ok(backup);
            }
        }
        if backup.is_none() {
            return Err(AppError::NotFound(format!("space `{id}` is not installed")));
        }
        self.write_state().errors.remove(id);
        Ok(backup)
    }
}

pub(crate) async fn require_space_enabled_middleware(
    axum::extract::State((state, space_id)): axum::extract::State<(
        crate::state::AppState,
        &'static str,
    )>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Result<axum::response::Response> {
    require_space_enabled(&state.runtime, space_id)?;
    Ok(next.run(request).await)
}

pub(crate) fn require_space_enabled(
    runtime: &crate::runtime_state::RuntimeState,
    id: &str,
) -> Result<()> {
    match runtime.spaces() {
        Some(spaces) => spaces.require_enabled(id),
        None => Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: format!("space `{id}` is off"),
        }),
    }
}

pub(crate) async fn install_space_and_enable(
    runtime: &crate::runtime_state::RuntimeState,
    source: &str,
) -> Result<SpaceView> {
    let spaces = runtime
        .spaces()
        .ok_or_else(|| AppError::Validation("spaces runtime is not initialized".into()))?;
    let id = spaces.install_package(source).await?;
    let was_installed = spaces.ledger().is_installed(&id).await?;
    update_space_enabled_config(runtime, &id, Some(true)).await?;
    if !was_installed && spaces.is_enabled(&id) {
        seed_space_starter_bots(runtime, spaces.as_ref(), &id).await?;
    }
    find_space_view(
        spaces.as_ref(),
        &id,
        &format!("space `{id}` is not installed"),
    )
    .await
}

pub(crate) async fn toggle_space_enabled(
    runtime: &crate::runtime_state::RuntimeState,
    id: &str,
    want_enabled: Option<bool>,
) -> Result<SpaceView> {
    let not_in_build = format!("space `{id}` is not in this build");
    let spaces = runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(not_in_build.clone()))?;
    spaces.ledger().space(id)?;
    let was_installed = spaces.ledger().is_installed(id).await?;
    update_space_enabled_config(runtime, id, want_enabled).await?;
    if !was_installed && spaces.is_enabled(id) {
        seed_space_starter_bots(runtime, spaces.as_ref(), id).await?;
    }
    find_space_view(spaces.as_ref(), id, &not_in_build).await
}

pub(crate) async fn uninstall_space(
    runtime: &crate::runtime_state::RuntimeState,
    id: &str,
) -> Result<Option<PathBuf>> {
    let spaces = runtime
        .spaces()
        .ok_or_else(|| AppError::NotFound(format!("space `{id}` is not in this build")))?;
    let backup = spaces.uninstall(id).await?;
    let guard = runtime.config_store().lock_write().await?;
    let mut updated = guard.load_config()?;
    if updated.spaces.enabled.iter().any(|item| item == id) {
        updated.spaces.enabled.retain(|item| item != id);
        guard.save_config(&updated)?;
        runtime.update_config(Arc::new(updated));
    }
    drop(guard);
    Ok(backup)
}

async fn update_space_enabled_config(
    runtime: &crate::runtime_state::RuntimeState,
    id: &str,
    want_enabled: Option<bool>,
) -> Result<()> {
    let guard = runtime.config_store().lock_write().await?;
    let mut updated = guard.load_config()?;
    let currently_enabled = updated.spaces.enabled.iter().any(|item| item == id);
    let next_enabled = want_enabled.unwrap_or(!currently_enabled);
    if next_enabled {
        if !currently_enabled {
            updated.spaces.enabled.push(id.to_owned());
        }
    } else {
        updated.spaces.enabled.retain(|item| item != id);
    }
    guard.save_config(&updated)?;
    runtime.switch_spaces(&updated.spaces).await;
    Ok(())
}

async fn find_space_view(spaces: &SpaceHost, id: &str, missing_msg: &str) -> Result<SpaceView> {
    spaces
        .status()
        .await?
        .into_iter()
        .find(|space| space.id == id)
        .ok_or_else(|| AppError::NotFound(missing_msg.to_owned()))
}

async fn seed_space_starter_bots(
    runtime: &crate::runtime_state::RuntimeState,
    spaces: &SpaceHost,
    space_id: &str,
) -> Result<()> {
    let space = spaces.ledger().space(space_id)?.clone();
    let starters = rushdino_space::checked_starter_bots(space.as_ref())?;
    if starters.is_empty() {
        return Ok(());
    }
    let offline = if runtime.engine_opt().is_none() {
        Some(crate::agent_workspace_service::offline_agent_manager(runtime).await?)
    } else {
        None
    };
    let engine = runtime.engine_opt();
    let manager = engine
        .as_ref()
        .map(|eng| eng.agent_manager())
        .or(offline.as_ref())
        .expect("agent manager");
    for template in starters {
        if manager.get(&template.name).is_none() {
            manager.save_bot(&template).await?;
        }
    }
    Ok(())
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
