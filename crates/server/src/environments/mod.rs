//! Runnable environments (see docs/adr/0039-runnable-environments-per-task-phase.md).
//!
//! An environment is a branch worktree at `<project folder>/.rushdino/worktrees/<id>` with the
//! services declared in its `.rushdino/environment.toml`, reached at
//! `http://<id>.<project>.localhost:<port>` through the web listener (`shared`) or the
//! environment proxy (`dedicated`). Rows live in `workflow_environments`; services run as
//! Supervisor service launches, and a restarted server stops whatever a crash left running.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, OnceLock},
    time::Duration,
};

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Mutex;

use rushdino_common::{digest::sha256_hex, AppError, Result};

use rushdino_common::config::ProcessConfig;

use crate::commands::process::Backend;

mod data;
mod git;
mod handoff;
mod process;
pub mod proxy;
mod spec;
mod store;
mod supervised;

pub use handoff::{HandoffAction, HandoffOutcome, Preflight};
pub use spec::ProxyRequest;
use spec::{DataSpec, PortRequest, Spec, SPEC_PATH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentState {
    Provisioning,
    Ready,
    Stopped,
    Failed,
    /// Merged into its base branch; the worktree and database are gone, the row stays as a trace.
    HandedOff,
    /// Discarded by the operator; the worktree and database are gone, the branch stays.
    Discarded,
}

impl EnvironmentState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Provisioning => "provisioning",
            Self::Ready => "ready",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::HandedOff => "handed_off",
            Self::Discarded => "discarded",
        }
    }

    /// A handed-off or discarded environment has nothing left to start, stop or release.
    pub fn is_final(self) -> bool {
        matches!(self, Self::HandedOff | Self::Discarded)
    }
}

/// Which listener serves an environment's URL, resolved at creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    /// The web listener, routed by `Host` before operator admission.
    Shared,
    /// The environment proxy on `environments.proxy_port`.
    Dedicated,
}

impl ProxyMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Dedicated => "dedicated",
        }
    }

    fn parse(text: &str) -> Result<Self> {
        match text {
            "shared" => Ok(Self::Shared),
            "dedicated" => Ok(Self::Dedicated),
            other => Err(AppError::Agent(format!("unknown proxy mode {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    Starting,
    Running,
    Stopped,
    Failed,
}

impl ServiceState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }

    /// Whether a Supervisor domain may still hold the service's processes.
    fn live(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceRecord {
    pub name: String,
    pub primary: bool,
    pub port: Option<u16>,
    pub running: bool,
    pub state: ServiceState,
    /// The Supervisor domain of the current or last launch.
    #[serde(skip)]
    pub domain_label: Option<String>,
    #[serde(skip)]
    pub execution_id: Option<String>,
}

impl ServiceRecord {
    fn set(&mut self, state: ServiceState) {
        self.state = state;
        self.running = state == ServiceState::Running;
    }
}

/// The Workflow node that created an environment; empty for operator-created ones. A run
/// without a Task leaves `task_id` and `phase_id` empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Owner {
    pub task_id: Option<String>,
    pub phase_id: Option<String>,
    pub workflow_id: Option<String>,
    /// One environment per Workflow node: creating again for the same node, as a retried
    /// attempt does, returns it.
    pub node_id: Option<String>,
}

/// One HTTP GET against an environment's primary service, tied to the commit it serves.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub status: u16,
    pub body: String,
    pub truncated: bool,
    /// The worktree HEAD the services started from.
    pub candidate_commit: Option<String>,
    /// The worktree HEAD at the probe.
    pub head_commit: String,
    /// The worktree has moved past the running candidate; restart before trusting the answer.
    pub stale: bool,
}

/// Body bytes a probe returns.
const PROBE_BODY_MAX: usize = 64 << 10;
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// What the API returns, before `view` adds URLs.
#[derive(Debug, Clone, Serialize)]
pub struct EnvironmentRecord {
    pub id: String,
    pub project_id: String,
    pub project_slug: String,
    pub repository: PathBuf,
    pub worktree: PathBuf,
    pub branch: String,
    pub base_commit: String,
    /// The branch a merge or pull request targets: the requested base, else the branch the
    /// project folder had checked out; `None` from a detached HEAD.
    pub base_ref: Option<String>,
    pub candidate_commit: Option<String>,
    pub owner: Owner,
    pub proxy: ProxyMode,
    pub state: EnvironmentState,
    pub services: Vec<ServiceRecord>,
    pub error: Option<String>,
    /// `[data] strategy` at the base commit: `none`, `sqlite-copy` or `postgres-template`.
    pub data_strategy: String,
    /// The environment's database: the worktree-relative SQLite file or the Postgres database.
    pub data_ref: Option<String>,
    /// The pull request opened from the branch, by a handoff or a Workflow's `environment.release`.
    pub pr_url: Option<String>,
    pub created_at: String,
    /// When set, the environment is removed once this time passes.
    pub expires_at: Option<String>,
}

pub struct CreateRequest {
    pub project_id: String,
    pub folder_id: Option<String>,
    pub base: Option<String>,
    /// Overrides the declaration's `[access] proxy`.
    pub proxy: Option<ProxyRequest>,
    pub owner: Owner,
}

pub struct EnvironmentService {
    root: PathBuf,
    data_dir: PathBuf,
    pool: Arc<SqlitePool>,
    /// The Supervisor backend for services, verified on first use. It is independent of
    /// `commands.process.enabled`, which gates agent `exec.process`.
    process: ProcessConfig,
    backend: OnceLock<Backend>,
    /// Serializes create/start/stop/remove per environment; held through setup. Reads go to
    /// SQLite and never wait on it.
    locks: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Ports and modes of ready primary services, read by the proxies without awaiting.
    routes: StdMutex<HashMap<String, (u16, ProxyMode)>>,
    proxy_port: OnceLock<u16>,
    shared_port: OnceLock<u16>,
    /// `createdb`/`dropdb`'s directory and the admin URL, when set instead of discovered.
    postgres: OnceLock<(PathBuf, data::AdminUrl)>,
    /// `gh`, when set instead of looked up on `PATH`.
    gh: OnceLock<PathBuf>,
}

impl EnvironmentService {
    /// Setup logs live under `<data_dir>/environments/<id>/`; nothing is loaded until `recover`.
    pub fn new(data_dir: &Path, pool: Arc<SqlitePool>, process: ProcessConfig) -> Self {
        Self {
            root: data_dir.join("environments"),
            data_dir: data_dir.to_path_buf(),
            pool,
            process: ProcessConfig {
                enabled: true,
                ..process
            },
            backend: OnceLock::new(),
            locks: StdMutex::new(HashMap::new()),
            routes: StdMutex::new(HashMap::new()),
            proxy_port: OnceLock::new(),
            shared_port: OnceLock::new(),
            postgres: OnceLock::new(),
            gh: OnceLock::new(),
        }
    }

    /// Uses `bin_dir` and `admin_url` for `postgres-template` instead of `PATH` and
    /// `DATABASE_ADMIN_URL`.
    #[doc(hidden)]
    pub fn set_postgres(&self, bin_dir: PathBuf, admin_url: &str) -> Result<()> {
        let _ = self
            .postgres
            .set((bin_dir, data::AdminUrl::parse(admin_url)?));
        Ok(())
    }

    /// Where `createdb` and `dropdb` live and how they connect.
    fn postgres(&self) -> Result<(PathBuf, data::AdminUrl)> {
        if let Some(found) = self.postgres.get() {
            return Ok(found.clone());
        }
        let admin = data::AdminUrl::from_server()?;
        let bin = data::find_bin_dir(std::env::var_os("PATH"), &data::well_known_bin_dirs())
            .ok_or_else(|| {
                AppError::Validation(
                    "[data] postgres-template needs createdb and dropdb on PATH or in a Homebrew \
                     postgresql@N keg; install the PostgreSQL client tools"
                        .into(),
                )
            })?;
        Ok((bin, admin))
    }

    fn backend(&self) -> &Backend {
        self.backend
            .get_or_init(|| Backend::detect(&self.process, &self.data_dir))
    }

    /// Records the port of the dedicated environment proxy.
    pub fn set_proxy_port(&self, port: u16) {
        let _ = self.proxy_port.set(port);
    }

    /// Records the port of the web listener, which then serves `shared` environments.
    pub fn set_shared_port(&self, port: u16) {
        let _ = self.shared_port.set(port);
    }

    /// The primary service port of a ready environment served by `mode`.
    pub fn route(&self, id: &str, mode: ProxyMode) -> Option<u16> {
        let routes = self.routes.lock().ok()?;
        let (port, routed) = routes.get(id).copied()?;
        (routed == mode).then_some(port)
    }

    fn lock(&self, id: &str) -> Result<Arc<Mutex<()>>> {
        Ok(self
            .locks
            .lock()
            .map_err(|_| AppError::Agent("environment registry poisoned".into()))?
            .entry(id.to_owned())
            .or_default()
            .clone())
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    fn set_route(&self, record: &EnvironmentRecord, port: Option<u16>) {
        if let Ok(mut routes) = self.routes.lock() {
            match port {
                Some(port) => routes.insert(record.id.clone(), (port, record.proxy)),
                None => routes.remove(&record.id),
            };
        }
    }

    /// The `*.localhost` URL of an environment, whether or not it is running.
    pub fn url(&self, record: &EnvironmentRecord) -> Option<String> {
        let port = match record.proxy {
            ProxyMode::Shared => self.shared_port.get(),
            ProxyMode::Dedicated => self.proxy_port.get(),
        }?;
        Some(format!(
            "http://{}.{}.localhost:{port}/",
            record.id, record.project_slug
        ))
    }

    /// The API view of a record: adds the proxy and direct URLs.
    pub fn view(&self, record: &EnvironmentRecord) -> serde_json::Value {
        let mut value = serde_json::to_value(record).unwrap_or_default();
        let primary = record.services.iter().find(|s| s.primary);
        let ready = record.state == EnvironmentState::Ready;
        value["url"] = match ready.then(|| self.url(record)).flatten() {
            Some(url) => url.into(),
            None => serde_json::Value::Null,
        };
        value["direct_url"] = match (ready, primary.and_then(|s| s.port)) {
            (true, Some(port)) => format!("http://127.0.0.1:{port}/").into(),
            _ => serde_json::Value::Null,
        };
        value
    }

    pub async fn list(&self) -> Result<Vec<EnvironmentRecord>> {
        store::list(&self.pool).await
    }

    /// The environments a Task's Workflows created, newest first.
    pub async fn list_for_task(&self, task_id: &str) -> Result<Vec<EnvironmentRecord>> {
        store::for_task(&self.pool, task_id).await
    }

    /// Records the pull request a Workflow opened from the environment's branch.
    pub async fn record_pr(&self, id: &str, url: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        record.pr_url = Some(handoff::checked_pr_url(url)?);
        store::save(&self.pool, &record).await?;
        Ok(record)
    }

    pub async fn get(&self, id: &str) -> Result<EnvironmentRecord> {
        store::load(&self.pool, id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("environment {id} not found")))
    }

    fn resolve_proxy(&self, request: ProxyRequest) -> Result<ProxyMode> {
        match request {
            ProxyRequest::Dedicated => Ok(ProxyMode::Dedicated),
            ProxyRequest::Shared if self.shared_port.get().is_some() => Ok(ProxyMode::Shared),
            ProxyRequest::Shared => Err(AppError::Validation(
                "proxy = \"shared\" needs the web listener; enable web.enabled or use \"dedicated\""
                    .into(),
            )),
            ProxyRequest::Auto if self.shared_port.get().is_some() => Ok(ProxyMode::Shared),
            ProxyRequest::Auto => Ok(ProxyMode::Dedicated),
        }
    }

    /// Creates the worktree, runs setup and starts the services. A failure after the worktree
    /// exists keeps it, `failed`, for inspection; `remove` cleans it up.
    /// For a Workflow node that already created one, returns that environment, started again
    /// if it was stopped; a failed one is removed and created afresh.
    pub async fn create(&self, request: CreateRequest) -> Result<EnvironmentRecord> {
        if let (Some(workflow), Some(node)) = (&request.owner.workflow_id, &request.owner.node_id) {
            if let Some(existing) = store::by_node(&self.pool, workflow, node).await? {
                match existing.state {
                    EnvironmentState::Ready => return Ok(existing),
                    EnvironmentState::Stopped => return self.start(&existing.id).await,
                    EnvironmentState::Failed => {
                        self.remove(&existing.id).await?;
                    }
                    // The operator already decided this one; a retried node gets a new
                    // environment and the old row stays, detached from the node, as a trace.
                    EnvironmentState::HandedOff | EnvironmentState::Discarded => {
                        store::detach_node(&self.pool, &existing.id).await?;
                    }
                    EnvironmentState::Provisioning => {
                        return Err(AppError::Conflict(format!(
                            "node {node} is still setting up environment {}",
                            existing.id
                        )))
                    }
                }
            }
        }
        if let Some(refusal) = supervised::unavailable(self.backend()) {
            return Err(refusal);
        }
        let (name, folder) = self.project_folder(&request).await?;
        let repository = git::repository_root(&folder).await?;
        let base = request.base.as_deref().unwrap_or("HEAD");
        let base_commit = git::resolve_commit(&repository, base).await?;
        let base_ref = match &request.base {
            Some(base) => Some(base.clone()),
            None => git::current_branch(&repository).await?,
        };
        let spec_text = git_show(&repository, &base_commit, SPEC_PATH).await?;
        let spec = Spec::parse(&spec_text)?;
        let proxy = self.resolve_proxy(request.proxy.unwrap_or(spec.proxy))?;

        let admin = match spec.data {
            DataSpec::PostgresTemplate { .. } => Some(self.postgres()?),
            _ => None,
        };
        if let DataSpec::SqliteCopy { source } = &spec.data {
            data::check_inside(&repository, source)?;
        }

        let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let slug = slug(&name);
        let branch = format!("rushdino/{slug}-{id}");
        if git::branch_exists(&repository, &branch).await? {
            return Err(AppError::Conflict(format!(
                "branch {branch} already exists"
            )));
        }
        let worktree = repository.join(git::WORKTREES_DIR).join(&id);
        let mut record = EnvironmentRecord {
            id: id.clone(),
            project_id: request.project_id,
            project_slug: slug,
            repository: repository.clone(),
            worktree: worktree.clone(),
            branch: branch.clone(),
            base_commit: base_commit.clone(),
            base_ref,
            candidate_commit: None,
            owner: request.owner,
            proxy,
            state: EnvironmentState::Provisioning,
            services: spec
                .services
                .iter()
                .map(|s| ServiceRecord {
                    name: s.name.clone(),
                    primary: s.primary,
                    port: None,
                    running: false,
                    state: ServiceState::Stopped,
                    domain_label: None,
                    execution_id: None,
                })
                .collect(),
            error: None,
            data_strategy: spec.data.strategy().to_owned(),
            // Recorded before `createdb` runs, so `remove` drops a half-made database too.
            data_ref: match &spec.data {
                DataSpec::None => None,
                DataSpec::SqliteCopy { source } => Some(source.to_string_lossy().into_owned()),
                DataSpec::PostgresTemplate { .. } => Some(data::database_name(&id)),
            },
            pr_url: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            expires_at: None,
        };
        let lock = self.lock(&id)?;
        let _guard = lock.lock().await;
        store::insert(
            &self.pool,
            &record,
            request.folder_id.as_deref(),
            &sha256_hex(&spec_text),
        )
        .await?;

        let outcome = async {
            git::exclude_worktrees(&repository).await?;
            std::fs::create_dir_all(worktree.parent().unwrap_or(&repository))?;
            git::add_worktree(&repository, &worktree, &branch, &base_commit).await?;
            git::copy_included(&repository, &worktree).await?;
            std::fs::create_dir_all(self.dir(&id))?;
            match (&spec.data, &record.data_ref, &admin) {
                (DataSpec::SqliteCopy { source }, _, _) => {
                    data::copy_sqlite(&repository.join(source), &worktree.join(source)).await?;
                }
                (
                    DataSpec::PostgresTemplate { template, .. },
                    Some(database),
                    Some((bin, admin)),
                ) => {
                    data::create_database(bin, admin, template, database).await?;
                }
                _ => {}
            }
            let data = data_vars(&record, &spec.data, admin.as_ref().map(|(_, admin)| admin));
            let log = process::log_path(&self.dir(&id), "setup");
            let hook = worktree.join(git::SETUP_HOOK);
            if hook.exists() {
                use std::os::unix::fs::PermissionsExt;
                if hook.metadata()?.permissions().mode() & 0o111 == 0 {
                    return Err(AppError::Validation(format!(
                        "{} is not executable",
                        git::SETUP_HOOK
                    )));
                }
                let mut env = self.environment_vars(&record, &data, None);
                env.push((
                    "RUSHDINO_WORKTREE".to_owned(),
                    worktree.display().to_string(),
                ));
                env.push((
                    "RUSHDINO_WORKTREE_SOURCE".to_owned(),
                    repository.display().to_string(),
                ));
                process::run_to_end(
                    process::Launch {
                        run: &format!("./{}", git::SETUP_HOOK),
                        worktree: &worktree,
                        log: &log,
                        env,
                    },
                    spec.setup_timeout,
                )
                .await?;
            }
            // Seed runs once, after setup installed what it needs; `start` does not repeat it.
            for run in spec.setup.iter().chain(&spec.seed) {
                process::run_to_end(
                    process::Launch {
                        run,
                        worktree: &worktree,
                        log: &log,
                        env: self.environment_vars(&record, &data, None),
                    },
                    spec.setup_timeout,
                )
                .await?;
            }
            self.start_services(&mut record, &spec, &data).await
        }
        .await;
        self.settle(&mut record, outcome).await
    }

    pub async fn start(&self, id: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        if record.state == EnvironmentState::Ready {
            return Ok(record);
        }
        refuse_final(&record)?;
        if let Some(refusal) = supervised::unavailable(self.backend()) {
            return Err(refusal);
        }
        if !record.worktree.is_dir() {
            return Err(AppError::Conflict(format!(
                "environment {id} has no worktree; remove it and create a new one"
            )));
        }
        let outcome = async {
            self.stop_services(&mut record, "restart").await?;
            let text = std::fs::read_to_string(record.worktree.join(SPEC_PATH))?;
            let spec = Spec::parse(&text)?;
            let data = self.data_vars(&record).await?;
            self.start_services(&mut record, &spec, &data).await
        }
        .await;
        self.settle(&mut record, outcome).await
    }

    pub async fn stop(&self, id: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        if record.state.is_final() {
            return Ok(record);
        }
        let stopped = self.stop_services(&mut record, "stopped").await;
        if record.state != EnvironmentState::Failed {
            record.state = EnvironmentState::Stopped;
        }
        store::save(&self.pool, &record).await?;
        stopped?;
        Ok(record)
    }

    /// Stops the services, drops a `postgres-template` database, removes the worktree (and a
    /// copied SQLite file with it) and forgets the environment; the branch stays. When the drop
    /// fails the row stays, with the error, so a later `remove` or the collector tries again.
    pub async fn remove(&self, id: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        self.stop_services(&mut record, "removed").await?;
        if let Err(error) = self.drop_data(&record).await {
            record.error = Some(error.to_string());
            store::save(&self.pool, &record).await?;
            return Err(error);
        }
        git::remove_worktree(&record.repository, &record.worktree).await?;
        store::delete(&self.pool, id).await?;
        if let Ok(mut locks) = self.locks.lock() {
            locks.remove(id);
        }
        for dir in [
            self.dir(id),
            self.backend().supervisor_home(&supervised::task(id)),
        ] {
            if dir.exists() {
                std::fs::remove_dir_all(dir)?;
            }
        }
        Ok(record)
    }

    /// Drops a `postgres-template` database; a SQLite copy goes with the worktree.
    async fn drop_data(&self, record: &EnvironmentRecord) -> Result<()> {
        let ("postgres-template", Some(database)) =
            (record.data_strategy.as_str(), record.data_ref.as_deref())
        else {
            return Ok(());
        };
        let (bin, admin) = self.postgres()?;
        data::drop_database(&bin, &admin, database)
            .await
            .map_err(|error| {
                AppError::Validation(format!("database {database} was not dropped: {error}"))
            })
    }

    /// The last `lines` lines of a service's log, or of setup with `service = "setup"`.
    pub async fn logs(&self, id: &str, service: Option<&str>, lines: usize) -> Result<String> {
        let record = self.get(id).await?;
        let lines = lines.clamp(1, 2000);
        let name = match service {
            Some(name) => name.to_owned(),
            None => record
                .services
                .iter()
                .find(|s| s.primary)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "setup".to_owned()),
        };
        if name == "setup" {
            return Ok(process::tail(
                &process::log_path(&self.dir(id), "setup"),
                lines,
            ));
        }
        let service = record
            .services
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| AppError::NotFound(format!("environment {id} has no service {name}")))?;
        Ok(match &service.domain_label {
            Some(domain) => process::tail(&supervised::log_path(self.backend(), id, domain), lines),
            None => String::new(),
        })
    }

    /// Stops what a previous server left running: every service still recorded `starting` or
    /// `running` has its Supervisor domain stopped. Ready environments come back `stopped`; one
    /// interrupted in setup comes back `failed`.
    pub async fn recover(&self) {
        let records = match self.list().await {
            Ok(records) => records,
            Err(error) => {
                tracing::warn!(%error, "environments were not recovered");
                return;
            }
        };
        for mut record in records {
            let interrupted = matches!(
                record.state,
                EnvironmentState::Ready | EnvironmentState::Provisioning
            );
            if !interrupted && !record.services.iter().any(|s| s.state.live()) {
                continue;
            }
            let Ok(lock) = self.lock(&record.id) else {
                return;
            };
            let _guard = lock.lock().await;
            if let Err(error) = self.stop_services(&mut record, "server_restart").await {
                tracing::warn!(%error, id = %record.id, "orphaned environment services were not stopped");
            } else {
                tracing::info!(id = %record.id, "stopped environment services left by the previous server");
            }
            match record.state {
                EnvironmentState::Ready => record.state = EnvironmentState::Stopped,
                EnvironmentState::Provisioning => {
                    record.state = EnvironmentState::Failed;
                    record.error =
                        Some("the server stopped while the environment was being set up".into());
                }
                _ => {}
            }
            if let Err(error) = store::save(&self.pool, &record).await {
                tracing::warn!(%error, id = %record.id, "recovered environment not saved");
            }
        }
    }

    /// Stops every running service; called on graceful server shutdown.
    pub async fn stop_all(&self) {
        let Ok(records) = self.list().await else {
            return;
        };
        for mut record in records {
            if !record.services.iter().any(|s| s.state.live()) {
                continue;
            }
            let Ok(lock) = self.lock(&record.id) else {
                return;
            };
            // A create or start still in setup ends with the process; the next start reaps it.
            let Ok(_guard) =
                tokio::time::timeout(std::time::Duration::from_secs(5), lock.lock()).await
            else {
                tracing::warn!(id = %record.id, "environment operation still running at shutdown; not waiting");
                continue;
            };
            if let Err(error) = self.stop_services(&mut record, "server_shutdown").await {
                tracing::warn!(%error, id = %record.id, "environment services not stopped at shutdown");
            }
            record.state = EnvironmentState::Stopped;
            if let Err(error) = store::save(&self.pool, &record).await {
                tracing::warn!(%error, id = %record.id, "cannot save stopped environment");
            }
        }
    }

    async fn start_services(
        &self,
        record: &mut EnvironmentRecord,
        spec: &Spec,
        data: &[(String, String)],
    ) -> Result<()> {
        record.candidate_commit = Some(git::resolve_commit(&record.worktree, "HEAD").await?);
        let mut ports = Vec::with_capacity(spec.services.len());
        for service in &spec.services {
            ports.push(match service.port {
                PortRequest::Auto => process::free_port()?,
                PortRequest::Fixed(port) => port,
            });
        }
        for (service, port) in spec.services.iter().zip(&ports) {
            if let Some(row) = record.services.iter_mut().find(|s| s.name == service.name) {
                row.port = Some(*port);
            }
        }
        for (service, port) in spec.services.iter().zip(ports) {
            let (execution, domain) = supervised::new_ids();
            let env = self.environment_vars(record, data, Some(port));
            let Some(index) = record.services.iter().position(|s| s.name == service.name) else {
                return Err(AppError::Validation(format!(
                    "service {} is not declared at the environment's base commit",
                    service.name
                )));
            };
            let row = &mut record.services[index];
            row.execution_id = Some(execution.clone());
            row.domain_label = Some(domain.clone());
            row.set(ServiceState::Starting);
            store::save(&self.pool, record).await?;
            supervised::start(
                self.backend(),
                supervised::ServiceLaunch {
                    environment: &record.id,
                    execution: &execution,
                    domain: &domain,
                    run: &service.run,
                    worktree: &record.worktree,
                    env,
                },
            )
            .await?;
            supervised::wait_ready(
                self.backend(),
                &record.id,
                &execution,
                port,
                service.ready_http.as_deref(),
                service.ready_timeout,
                &supervised::log_path(self.backend(), &record.id, &domain),
            )
            .await
            .map_err(|error| AppError::Validation(format!("service {}: {error}", service.name)))?;
            record.services[index].set(ServiceState::Running);
        }
        Ok(())
    }

    /// Stops every service whose domain may still be alive; the first failure is returned after
    /// the others were tried, and its service stays recorded live.
    async fn stop_services(&self, record: &mut EnvironmentRecord, reason: &str) -> Result<()> {
        self.set_route(record, None);
        let mut first = None;
        for index in 0..record.services.len() {
            let service = &record.services[index];
            if !service.state.live() {
                continue;
            }
            let outcome = match &service.execution_id {
                Some(execution) => {
                    supervised::stop(self.backend(), &record.id, execution, reason).await
                }
                None => Ok(()),
            };
            match outcome {
                Ok(()) => record.services[index].set(ServiceState::Stopped),
                Err(error) => {
                    first.get_or_insert(error);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }

    async fn settle(
        &self,
        record: &mut EnvironmentRecord,
        outcome: Result<()>,
    ) -> Result<EnvironmentRecord> {
        match outcome {
            Ok(()) => {
                record.state = EnvironmentState::Ready;
                record.error = None;
                let primary = record
                    .services
                    .iter()
                    .find(|s| s.primary)
                    .and_then(|s| s.port);
                self.set_route(record, primary);
                store::save(&self.pool, record).await?;
                Ok(record.clone())
            }
            Err(error) => {
                record.state = EnvironmentState::Failed;
                record.error = Some(error.to_string());
                if let Err(stop) = self.stop_services(record, "failed").await {
                    tracing::warn!(error = %stop, id = %record.id, "failed environment services not stopped");
                }
                for service in &mut record.services {
                    if service.state == ServiceState::Stopped && service.execution_id.is_some() {
                        service.set(ServiceState::Failed);
                    }
                }
                store::save(&self.pool, record).await?;
                Err(error)
            }
        }
    }

    /// The `RUSHDINO_ENV_*` and database variables a session working in the environment
    /// receives.
    pub async fn session_vars(&self, record: &EnvironmentRecord) -> Result<Vec<(String, String)>> {
        let data = self.data_vars(record).await?;
        Ok(self.environment_vars(record, &data, None))
    }

    fn environment_vars(
        &self,
        record: &EnvironmentRecord,
        data: &[(String, String)],
        port: Option<u16>,
    ) -> Vec<(String, String)> {
        let mut vars = environment_vars(record, self.url(record), port);
        vars.extend_from_slice(data);
        vars
    }

    /// The database variables, from the declaration at the base commit.
    async fn data_vars(&self, record: &EnvironmentRecord) -> Result<Vec<(String, String)>> {
        if record.data_ref.is_none() {
            return Ok(Vec::new());
        }
        let spec =
            Spec::parse(&git_show(&record.repository, &record.base_commit, SPEC_PATH).await?)?;
        let admin = match spec.data {
            DataSpec::PostgresTemplate { .. } => Some(self.postgres()?.1),
            _ => None,
        };
        Ok(data_vars(record, &spec.data, admin.as_ref()))
    }

    /// GETs `path` from the ready primary service over loopback and reports whether the
    /// worktree still sits on the commit the services started from.
    pub async fn probe(&self, id: &str, path: &str) -> Result<Probe> {
        if !path.starts_with('/') || path.chars().any(|c| c.is_control() || c == ' ') {
            return Err(AppError::Validation(
                "a probe path starts with / and has no spaces or control characters".into(),
            ));
        }
        let record = self.get(id).await?;
        let port = record
            .services
            .iter()
            .find(|s| s.primary)
            .filter(|s| record.state == EnvironmentState::Ready && s.running)
            .and_then(|s| s.port)
            .ok_or_else(|| {
                AppError::Conflict(format!(
                    "environment {id} is {}; start it before probing",
                    record.state.as_str()
                ))
            })?;
        let head_commit = git::resolve_commit(&record.worktree, "HEAD").await?;
        let client = reqwest::Client::builder()
            .timeout(PROBE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| AppError::Agent(e.to_string()))?;
        let mut response = client
            .get(format!("http://127.0.0.1:{port}{path}"))
            .send()
            .await
            .map_err(|e| AppError::Validation(format!("environment {id} did not answer: {e}")))?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| AppError::Validation(format!("environment {id} body: {e}")))?
        {
            let room = PROBE_BODY_MAX - body.len();
            if chunk.len() > room {
                body.extend_from_slice(&chunk[..room]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&chunk);
        }
        let stale = record.candidate_commit.as_deref() != Some(head_commit.as_str());
        Ok(Probe {
            status,
            body: String::from_utf8_lossy(&body).into_owned(),
            truncated,
            candidate_commit: record.candidate_commit,
            head_commit,
            stale,
        })
    }

    /// Stops the services and schedules removal after `ttl`; the worktree and branch stay
    /// until then. A released environment can still be started again.
    pub async fn release(&self, id: &str, ttl: Duration) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        refuse_final(&record)?;
        let stopped = self.stop_services(&mut record, "released").await;
        if record.state != EnvironmentState::Failed {
            record.state = EnvironmentState::Stopped;
        }
        let ttl = chrono::Duration::from_std(ttl).unwrap_or(chrono::Duration::MAX);
        record.expires_at = chrono::Utc::now().checked_add_signed(ttl).map(timestamp);
        store::save(&self.pool, &record).await?;
        stopped?;
        Ok(record)
    }

    /// Removes every environment whose `expires_at` passed; returns how many went.
    pub async fn collect_expired(&self) -> usize {
        let ids = match store::expired(&self.pool, &timestamp(chrono::Utc::now())).await {
            Ok(ids) => ids,
            Err(error) => {
                tracing::warn!(%error, "expired environments were not listed");
                return 0;
            }
        };
        let mut removed = 0;
        for id in ids {
            match self.remove(&id).await {
                Ok(_) => removed += 1,
                Err(error) => tracing::warn!(%error, %id, "expired environment not removed"),
            }
        }
        removed
    }

    async fn project_folder(&self, request: &CreateRequest) -> Result<(String, PathBuf)> {
        let name: Option<String> = sqlx::query_scalar("SELECT name FROM projects WHERE id = ?")
            .bind(&request.project_id)
            .fetch_optional(self.pool.as_ref())
            .await?;
        let name = name.ok_or_else(|| {
            AppError::NotFound(format!("project {} not found", request.project_id))
        })?;
        let folder: Option<String> = match &request.folder_id {
            Some(folder_id) => {
                let path = sqlx::query_scalar(
                    "SELECT path FROM project_folders WHERE id = ? AND project_id = ?",
                )
                .bind(folder_id)
                .bind(&request.project_id)
                .fetch_optional(self.pool.as_ref())
                .await?;
                Some(path.ok_or_else(|| {
                    AppError::NotFound(format!("folder {folder_id} is not in this project"))
                })?)
            }
            None => sqlx::query_scalar(
                "SELECT path FROM project_folders WHERE project_id = ? ORDER BY created_at, id LIMIT 1",
            )
            .bind(&request.project_id)
            .fetch_optional(self.pool.as_ref())
            .await?
            .or(sqlx::query_scalar::<_, Option<String>>("SELECT path FROM projects WHERE id = ?")
                .bind(&request.project_id)
                .fetch_one(self.pool.as_ref())
                .await?),
        };
        let folder = folder.filter(|p| !p.trim().is_empty()).ok_or_else(|| {
            AppError::Validation(format!(
                "project {} has no folder; link its repository first",
                request.project_id
            ))
        })?;
        Ok((name, PathBuf::from(folder)))
    }
}

fn refuse_final(record: &EnvironmentRecord) -> Result<()> {
    if record.state.is_final() {
        return Err(AppError::Conflict(format!(
            "environment {} is {}; create a new one",
            record.id,
            record.state.as_str()
        )));
    }
    Ok(())
}

/// `RUSHDINO_ENV_*` for setup and services; `PORT` is the service's own port.
fn environment_vars(
    record: &EnvironmentRecord,
    url: Option<String>,
    port: Option<u16>,
) -> Vec<(String, String)> {
    let mut vars = vec![
        ("RUSHDINO_ENV_ID".to_owned(), record.id.clone()),
        (
            "RUSHDINO_ENV_WORKSPACE".to_owned(),
            record.worktree.display().to_string(),
        ),
    ];
    if let Some(url) = url {
        vars.push(("RUSHDINO_ENV_URL".to_owned(), url));
    }
    for service in &record.services {
        if let Some(port) = service.port {
            vars.push((
                format!(
                    "RUSHDINO_ENV_PORT_{}",
                    service.name.to_ascii_uppercase().replace('-', "_")
                ),
                port.to_string(),
            ));
        }
    }
    if let Some(port) = port {
        vars.push(("PORT".to_owned(), port.to_string()));
    }
    vars
}

/// `RUSHDINO_ENV_DATABASE_PATH` for a SQLite copy; the declared variable and
/// `RUSHDINO_ENV_DATABASE_URL` for a Postgres database.
fn data_vars(
    record: &EnvironmentRecord,
    data: &DataSpec,
    admin: Option<&data::AdminUrl>,
) -> Vec<(String, String)> {
    let Some(reference) = &record.data_ref else {
        return Vec::new();
    };
    match (data, admin) {
        (DataSpec::SqliteCopy { .. }, _) => vec![(
            "RUSHDINO_ENV_DATABASE_PATH".to_owned(),
            record.worktree.join(reference).display().to_string(),
        )],
        (DataSpec::PostgresTemplate { url_env, .. }, Some(admin)) => {
            let url = admin.database_url(reference);
            vec![
                (url_env.clone(), url.clone()),
                ("RUSHDINO_ENV_DATABASE_URL".to_owned(), url),
            ]
        }
        _ => Vec::new(),
    }
}

async fn git_show(root: &Path, commit: &str, path: &str) -> Result<String> {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{commit}:{path}")])
        .output()
        .await?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "{path} is not committed at {}; commit an environment declaration first",
            &commit[..commit.len().min(12)]
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| AppError::Validation(format!("{path} is not UTF-8")))
}

/// How often released environments past their `expires_at` are removed.
const COLLECT_EVERY: Duration = Duration::from_secs(600);

/// Removes expired environments every `COLLECT_EVERY` until the service is dropped.
pub fn spawn_collector(environments: std::sync::Weak<EnvironmentService>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(COLLECT_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(environments) = environments.upgrade() else {
                return;
            };
            let removed = environments.collect_expired().await;
            if removed > 0 {
                tracing::info!(removed, "removed expired environments");
            }
        }
    });
}

/// A fixed-width UTC time, so `expires_at` compares as text.
fn timestamp(at: chrono::DateTime<chrono::Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

/// A DNS label from a project name.
fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_end_matches('-').chars().take(30).collect();
    let slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() {
        "project".to_owned()
    } else {
        slug
    }
}
