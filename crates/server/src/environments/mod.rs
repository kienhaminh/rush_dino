//! Runnable environments (design: docs/design/workflow-environments.md).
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
};

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::Mutex;

use rushdino_common::{digest::sha256_hex, AppError, Result};

use rushdino_common::config::ProcessConfig;

use crate::commands::process::Backend;

mod git;
mod process;
pub mod proxy;
mod spec;
mod store;
mod supervised;

pub use spec::ProxyRequest;
use spec::{PortRequest, Spec, SPEC_PATH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentState {
    Provisioning,
    Ready,
    Stopped,
    Failed,
}

impl EnvironmentState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Provisioning => "provisioning",
            Self::Ready => "ready",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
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
    pub proxy: ProxyMode,
    pub state: EnvironmentState,
    pub services: Vec<ServiceRecord>,
    pub error: Option<String>,
    pub created_at: String,
}

pub struct CreateRequest {
    pub project_id: String,
    pub folder_id: Option<String>,
    pub base: Option<String>,
    /// Overrides the declaration's `[access] proxy`.
    pub proxy: Option<ProxyRequest>,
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
        }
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

    /// The API view of a record: adds the proxy and direct URLs.
    pub fn view(&self, record: &EnvironmentRecord) -> serde_json::Value {
        let mut value = serde_json::to_value(record).unwrap_or_default();
        let primary = record.services.iter().find(|s| s.primary);
        let ready = record.state == EnvironmentState::Ready;
        let listener = match record.proxy {
            ProxyMode::Shared => self.shared_port.get(),
            ProxyMode::Dedicated => self.proxy_port.get(),
        };
        value["url"] = match (ready, listener) {
            (true, Some(port)) => format!(
                "http://{}.{}.localhost:{port}/",
                record.id, record.project_slug
            )
            .into(),
            _ => serde_json::Value::Null,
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
    pub async fn create(&self, request: CreateRequest) -> Result<EnvironmentRecord> {
        if let Some(refusal) = supervised::unavailable(self.backend()) {
            return Err(refusal);
        }
        let (name, folder) = self.project_folder(&request).await?;
        let repository = git::repository_root(&folder).await?;
        let base = request.base.as_deref().unwrap_or("HEAD");
        let base_commit = git::resolve_commit(&repository, base).await?;
        let spec_text = git_show(&repository, &base_commit, SPEC_PATH).await?;
        let spec = Spec::parse(&spec_text)?;
        let proxy = self.resolve_proxy(request.proxy.unwrap_or(spec.proxy))?;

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
            created_at: chrono::Utc::now().to_rfc3339(),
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
            std::fs::create_dir_all(self.dir(&id))?;
            let log = process::log_path(&self.dir(&id), "setup");
            for run in &spec.setup {
                process::run_to_end(
                    process::Launch {
                        run,
                        worktree: &worktree,
                        log: &log,
                        env: environment_vars(&record, None),
                    },
                    spec.setup_timeout,
                )
                .await?;
            }
            self.start_services(&mut record, &spec).await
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
            self.start_services(&mut record, &spec).await
        }
        .await;
        self.settle(&mut record, outcome).await
    }

    pub async fn stop(&self, id: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        let stopped = self.stop_services(&mut record, "stopped").await;
        if record.state != EnvironmentState::Failed {
            record.state = EnvironmentState::Stopped;
        }
        store::save(&self.pool, &record).await?;
        stopped?;
        Ok(record)
    }

    /// Stops the services, removes the worktree and forgets the environment; the branch stays.
    pub async fn remove(&self, id: &str) -> Result<EnvironmentRecord> {
        let lock = self.lock(id)?;
        let _guard = lock.lock().await;
        let mut record = self.get(id).await?;
        self.stop_services(&mut record, "removed").await?;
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

    async fn start_services(&self, record: &mut EnvironmentRecord, spec: &Spec) -> Result<()> {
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
            let env = environment_vars(record, Some(port));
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

fn environment_vars(record: &EnvironmentRecord, port: Option<u16>) -> Vec<(String, String)> {
    let mut vars = vec![
        ("RUSHDINO_ENV_ID".to_owned(), record.id.clone()),
        (
            "RUSHDINO_ENV_WORKSPACE".to_owned(),
            record.worktree.display().to_string(),
        ),
    ];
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
