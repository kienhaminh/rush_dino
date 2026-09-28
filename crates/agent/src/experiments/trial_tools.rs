//! The tools a Trial sees: the Variant's tool set with the same definitions,
//! run for real only where their effects stay in the Trial's copy and home.
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use serde_json::Value;

use rushdino_common::{AppError, Result};

use super::trials::TrialStore;
use crate::{
    seatbelt::{self, Confinement},
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::bash::references_sensitive_file,
};

/// Returned by a blocked tool without a fixture.
pub const TRIAL_UNAVAILABLE: &str = "not available in a trial";

/// Where a Trial's tools may act.
pub struct TrialEnv<'a> {
    pub copy: &'a Path,
    /// Live tools rebuilt against the Trial home, by name.
    pub home_tools: HashMap<String, Arc<dyn Tool>>,
    /// `None` where Seatbelt is unavailable; `bash` is then blocked.
    pub shell: Option<Arc<ConfinedShell>>,
    pub fixtures: &'a BTreeMap<String, String>,
    pub cache: &'a Arc<WebCache>,
}

/// Tools that start or wake another agent turn, touch state outside the
/// Trial's copy and home (the network, other agents), or cannot be confined
/// are blocked.
fn behaviour(name: &str, env: &TrialEnv<'_>) -> Behaviour {
    if let Some(tool) = env.home_tools.get(name) {
        return Behaviour::Home(tool.clone());
    }
    match name {
        "write"
        | "edit"
        | "glob"
        | "grep"
        | "message"
        | "conversation_history"
        | "knowledge_graph" => Behaviour::Run,
        "read" => Behaviour::ReadIn(env.copy.to_path_buf()),
        "web_search" | "web_fetch" => Behaviour::Cached(env.cache.clone()),
        "bash" => match &env.shell {
            Some(shell) => Behaviour::Confined(shell.clone()),
            None => Behaviour::Blocked(env.fixtures.get(name).cloned()),
        },
        _ => Behaviour::Blocked(env.fixtures.get(name).cloned()),
    }
}

/// Actions of a home tool that would wake an agent turn.
fn blocked_action(name: &str, args: &Value) -> bool {
    name == "cron_manage" && args.get("action").and_then(Value::as_str) == Some("run_now")
}

/// `bash` under Seatbelt: writes only to the copy and the Trial home, no network.
pub struct ConfinedShell {
    copy: PathBuf,
    confinement: Confinement,
    tmp: PathBuf,
    timeout: Duration,
}

impl ConfinedShell {
    /// `None` where Seatbelt is unavailable.
    pub fn new(
        copy: &Path,
        home: &Path,
        live_home: &Path,
        timeout: Duration,
    ) -> Result<Option<Arc<Self>>> {
        if !seatbelt::available() {
            return Ok(None);
        }
        let (copy, home) = (copy.canonicalize()?, home.canonicalize()?);
        Ok(Some(Arc::new(Self {
            confinement: Confinement {
                writable: vec![copy.clone(), home.clone()],
                unreadable: vec![live_home.canonicalize()?],
            },
            tmp: home.join("tmp"),
            copy,
            timeout,
        })))
    }

    async fn execute(&self, args: &Value) -> Result<String> {
        let command = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("command is required".to_owned()))?;
        if references_sensitive_file(command) {
            return Err(AppError::Validation(
                "Access denied: bash commands may not reference credential files.".to_owned(),
            ));
        }
        let cwd = match args.get("cwd").and_then(Value::as_str) {
            Some(cwd) => self.copy.join(cwd),
            None => self.copy.clone(),
        };
        let output = seatbelt::run(
            command,
            &cwd,
            &self.confinement,
            &[("TMPDIR", &self.tmp)],
            self.timeout,
        )
        .await?;
        Ok(format!(
            "status: {}\ncwd: {}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            cwd.display(),
            output.stdout,
            output.stderr
        ))
    }
}

/// First response to each web request of one input, shared by all its Trials.
pub struct WebCache {
    store: Arc<TrialStore>,
    input_id: String,
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl WebCache {
    pub fn new(store: Arc<TrialStore>, input_id: String) -> Self {
        Self {
            store,
            input_id,
            inflight: Mutex::default(),
        }
    }

    fn lock_for(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.inflight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key.to_owned())
            .or_default()
            .clone()
    }
}

/// The Trial's registry and session context over the live tools named in `tools`.
pub fn trial_tools(
    live: &[Arc<dyn Tool>],
    tools: &[String],
    env: &TrialEnv<'_>,
) -> (Arc<ToolRegistry>, Arc<SessionToolContext>) {
    let registry = ToolRegistry::new();
    let mut pool: Vec<Arc<dyn Tool>> = Vec::new();
    for inner in live
        .iter()
        .filter(|tool| tools.iter().any(|n| n == tool.name()))
    {
        let tool: Arc<dyn Tool> = Arc::new(TrialTool {
            behaviour: behaviour(inner.name(), env),
            inner: inner.clone(),
        });
        registry.insert(tool.clone());
        pool.push(tool);
    }
    (Arc::new(registry), Arc::new(SessionToolContext::new(pool)))
}

enum Behaviour {
    Run,
    Home(Arc<dyn Tool>),
    Confined(Arc<ConfinedShell>),
    ReadIn(PathBuf),
    Cached(Arc<WebCache>),
    Blocked(Option<String>),
}

struct TrialTool {
    inner: Arc<dyn Tool>,
    behaviour: Behaviour,
}

#[async_trait]
impl Tool for TrialTool {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn parameters(&self) -> Value {
        self.inner.parameters()
    }

    fn max_calls_per_turn(&self) -> Option<usize> {
        self.inner.max_calls_per_turn()
    }

    fn concurrency_safe(&self) -> bool {
        self.inner.concurrency_safe()
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.inner.timeout()
    }

    async fn execute(&self, mut args: Value) -> Result<String> {
        match &self.behaviour {
            Behaviour::Run => self.inner.execute(args).await,
            Behaviour::Home(_) if blocked_action(self.name(), &args) => {
                Ok(format!("{}: {TRIAL_UNAVAILABLE}", self.name()))
            }
            Behaviour::Home(tool) => tool.execute(args).await,
            Behaviour::Confined(shell) => shell.execute(&args).await,
            Behaviour::ReadIn(workspace) => {
                if let Some(path) = args.get("path").and_then(Value::as_str) {
                    if Path::new(path).is_relative() {
                        args["path"] = workspace.join(path).display().to_string().into();
                    }
                }
                self.inner.execute(args).await
            }
            Behaviour::Blocked(Some(fixture)) => Ok(fixture.clone()),
            Behaviour::Blocked(None) => Ok(format!("{}: {TRIAL_UNAVAILABLE}", self.name())),
            Behaviour::Cached(cache) => {
                let key = args.to_string();
                let slot = cache.lock_for(&format!("{}\n{key}", self.name()));
                let _guard = slot.lock().await;
                if let Some(response) = cache
                    .store
                    .cached_response(&cache.input_id, self.name(), &key)
                    .await?
                {
                    return Ok(response);
                }
                let response = self.inner.execute(args).await?;
                cache
                    .store
                    .cache_response(&cache.input_id, self.name(), &key, &response)
                    .await?;
                Ok(response)
            }
        }
    }
}
