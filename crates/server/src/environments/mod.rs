//! Runnable environments (spike, design: docs/design/workflow-environments.md).
//!
//! An environment is a branch worktree at `<project folder>/.rushdino/worktrees/<id>` with the
//! services declared in its `.rushdino/environment.toml`, reached through the loopback proxy at
//! `http://<id>.<project>.localhost:<proxy port>`. State is a JSON manifest per environment under
//! `<data_dir>/environments/<id>/`; services do not survive a server restart and come back
//! `stopped`.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, OnceLock},
};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::Mutex;

use rushdino_common::{AppError, Result};

mod git;
mod process;
pub mod proxy;
mod spec;

use spec::{PortRequest, Spec, SPEC_PATH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentState {
    Provisioning,
    Ready,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRecord {
    pub name: String,
    pub primary: bool,
    pub port: Option<u16>,
    pub running: bool,
}

/// What `state.json` holds and the API returns.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentRecord {
    pub id: String,
    pub project_id: String,
    pub project_slug: String,
    pub repository: PathBuf,
    pub worktree: PathBuf,
    pub branch: String,
    pub base_commit: String,
    pub state: EnvironmentState,
    pub services: Vec<ServiceRecord>,
    pub error: Option<String>,
    pub created_at: String,
}

pub struct CreateRequest {
    pub project_id: String,
    pub folder_id: Option<String>,
    pub base: Option<String>,
}

struct Entry {
    record: EnvironmentRecord,
    running: HashMap<String, process::Running>,
}

pub struct EnvironmentService {
    root: PathBuf,
    pool: Arc<SqlitePool>,
    /// Serializes create/start/stop/remove per environment; held through setup.
    entries: StdMutex<HashMap<String, Arc<Mutex<Entry>>>>,
    /// The last saved record of each environment, readable while an operation runs.
    records: StdMutex<HashMap<String, EnvironmentRecord>>,
    /// Ports of ready primary services, read by the proxy without awaiting.
    routes: StdMutex<HashMap<String, u16>>,
    proxy_port: OnceLock<u16>,
}

impl EnvironmentService {
    /// Loads the manifests under `<data_dir>/environments`; every environment starts `stopped`.
    pub fn new(data_dir: &Path, pool: Arc<SqlitePool>) -> Self {
        let root = data_dir.join("environments");
        let mut entries = HashMap::new();
        let mut records = HashMap::new();
        for dir in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let manifest = dir.path().join("state.json");
            let Ok(text) = std::fs::read_to_string(&manifest) else {
                continue;
            };
            let Ok(mut record) = serde_json::from_str::<EnvironmentRecord>(&text) else {
                tracing::warn!(path = %manifest.display(), "unreadable environment manifest");
                continue;
            };
            if matches!(
                record.state,
                EnvironmentState::Ready | EnvironmentState::Provisioning
            ) {
                tracing::warn!(
                    id = %record.id,
                    "environment services did not survive the restart; marked stopped"
                );
                record.state = EnvironmentState::Stopped;
            }
            for service in &mut record.services {
                service.running = false;
            }
            records.insert(record.id.clone(), record.clone());
            entries.insert(
                record.id.clone(),
                Arc::new(Mutex::new(Entry {
                    record,
                    running: HashMap::new(),
                })),
            );
        }
        Self {
            root,
            pool,
            entries: StdMutex::new(entries),
            records: StdMutex::new(records),
            routes: StdMutex::new(HashMap::new()),
            proxy_port: OnceLock::new(),
        }
    }

    /// Records the port the proxy listens on, for the URLs the API reports.
    pub fn set_proxy_port(&self, port: u16) {
        let _ = self.proxy_port.set(port);
    }

    /// The primary service port of a ready environment.
    pub fn route(&self, id: &str) -> Option<u16> {
        self.routes.lock().ok()?.get(id).copied()
    }

    fn entry(&self, id: &str) -> Result<Arc<Mutex<Entry>>> {
        self.entries
            .lock()
            .map_err(|_| AppError::Agent("environment registry poisoned".into()))?
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("environment {id} not found")))
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    fn save(&self, record: &EnvironmentRecord) -> Result<()> {
        let dir = self.dir(&record.id);
        std::fs::create_dir_all(&dir)?;
        let temp = dir.join("state.json.tmp");
        std::fs::write(
            &temp,
            serde_json::to_vec_pretty(record).map_err(|e| AppError::Agent(e.to_string()))?,
        )?;
        std::fs::rename(temp, dir.join("state.json"))?;
        if let Ok(mut records) = self.records.lock() {
            records.insert(record.id.clone(), record.clone());
        }
        Ok(())
    }

    fn set_route(&self, id: &str, port: Option<u16>) {
        if let Ok(mut routes) = self.routes.lock() {
            match port {
                Some(port) => routes.insert(id.to_owned(), port),
                None => routes.remove(id),
            };
        }
    }

    /// The API view of a record: adds the proxy and direct URLs.
    pub fn view(&self, record: &EnvironmentRecord) -> serde_json::Value {
        let mut value = serde_json::to_value(record).unwrap_or_default();
        let primary = record.services.iter().find(|s| s.primary);
        let ready = record.state == EnvironmentState::Ready;
        value["url"] = match (ready, self.proxy_port.get()) {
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

    pub async fn list(&self) -> Vec<EnvironmentRecord> {
        let mut records: Vec<_> = match self.records.lock() {
            Ok(records) => records.values().cloned().collect(),
            Err(_) => return Vec::new(),
        };
        records.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        records
    }

    pub async fn get(&self, id: &str) -> Result<EnvironmentRecord> {
        self.records
            .lock()
            .map_err(|_| AppError::Agent("environment registry poisoned".into()))?
            .get(id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("environment {id} not found")))
    }

    /// Creates the worktree, runs setup and starts the services. A failure after the worktree
    /// exists keeps it, `failed`, for inspection; `remove` cleans it up.
    pub async fn create(&self, request: CreateRequest) -> Result<EnvironmentRecord> {
        let (name, folder) = self.project_folder(&request).await?;
        let repository = git::repository_root(&folder).await?;
        let base = request.base.as_deref().unwrap_or("HEAD");
        let base_commit = git::resolve_commit(&repository, base).await?;
        let spec_text = git_show(&repository, &base_commit, SPEC_PATH).await?;
        let spec = Spec::parse(&spec_text)?;

        let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let slug = slug(&name);
        let branch = format!("rushdino/{slug}-{id}");
        if git::branch_exists(&repository, &branch).await? {
            return Err(AppError::Conflict(format!(
                "branch {branch} already exists"
            )));
        }
        let worktree = repository.join(git::WORKTREES_DIR).join(&id);
        let record = EnvironmentRecord {
            id: id.clone(),
            project_id: request.project_id,
            project_slug: slug,
            repository: repository.clone(),
            worktree: worktree.clone(),
            branch: branch.clone(),
            base_commit: base_commit.clone(),
            state: EnvironmentState::Provisioning,
            services: spec
                .services
                .iter()
                .map(|s| ServiceRecord {
                    name: s.name.clone(),
                    primary: s.primary,
                    port: None,
                    running: false,
                })
                .collect(),
            error: None,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        self.save(&record)?;
        let entry = Arc::new(Mutex::new(Entry {
            record,
            running: HashMap::new(),
        }));
        self.entries
            .lock()
            .map_err(|_| AppError::Agent("environment registry poisoned".into()))?
            .insert(id.clone(), entry.clone());

        let mut entry = entry.lock().await;
        let outcome = async {
            git::exclude_worktrees(&repository).await?;
            std::fs::create_dir_all(worktree.parent().unwrap_or(&repository))?;
            git::add_worktree(&repository, &worktree, &branch, &base_commit).await?;
            let log = process::log_path(&self.dir(&id), "setup");
            for run in &spec.setup {
                process::run_to_end(
                    process::Launch {
                        run,
                        worktree: &worktree,
                        log: &log,
                        env: environment_vars(&entry.record, None),
                    },
                    spec.setup_timeout,
                )
                .await?;
            }
            self.start_services(&mut entry, &spec).await
        }
        .await;
        self.settle(&mut entry, outcome)
    }

    pub async fn start(&self, id: &str) -> Result<EnvironmentRecord> {
        let entry = self.entry(id)?;
        let mut entry = entry.lock().await;
        if entry.record.state == EnvironmentState::Ready {
            return Ok(entry.record.clone());
        }
        if !entry.record.worktree.is_dir() {
            return Err(AppError::Conflict(format!(
                "environment {id} has no worktree; remove it and create a new one"
            )));
        }
        let outcome = async {
            let text = std::fs::read_to_string(entry.record.worktree.join(SPEC_PATH))?;
            let spec = Spec::parse(&text)?;
            self.start_services(&mut entry, &spec).await
        }
        .await;
        self.settle(&mut entry, outcome)
    }

    pub async fn stop(&self, id: &str) -> Result<EnvironmentRecord> {
        let entry = self.entry(id)?;
        let mut entry = entry.lock().await;
        self.stop_services(&mut entry).await;
        if entry.record.state != EnvironmentState::Failed {
            entry.record.state = EnvironmentState::Stopped;
        }
        self.save(&entry.record)?;
        Ok(entry.record.clone())
    }

    /// Stops the services, removes the worktree and forgets the environment; the branch stays.
    pub async fn remove(&self, id: &str) -> Result<EnvironmentRecord> {
        let entry = self.entry(id)?;
        let mut entry = entry.lock().await;
        self.stop_services(&mut entry).await;
        git::remove_worktree(&entry.record.repository, &entry.record.worktree).await?;
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(id);
        }
        if let Ok(mut records) = self.records.lock() {
            records.remove(id);
        }
        let dir = self.dir(id);
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(entry.record.clone())
    }

    /// The last `lines` lines of a service's log, or of setup with `service = "setup"`.
    pub async fn logs(&self, id: &str, service: Option<&str>, lines: usize) -> Result<String> {
        let record = self.get(id).await?;
        let name = match service {
            Some(name) => name.to_owned(),
            None => record
                .services
                .iter()
                .find(|s| s.primary)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "setup".to_owned()),
        };
        if name != "setup" && !record.services.iter().any(|s| s.name == name) {
            return Err(AppError::NotFound(format!(
                "environment {id} has no service {name}"
            )));
        }
        Ok(process::tail(
            &process::log_path(&self.dir(id), &name),
            lines.clamp(1, 2000),
        ))
    }

    /// Stops every running service; called on server shutdown.
    pub async fn stop_all(&self) {
        let entries: Vec<_> = match self.entries.lock() {
            Ok(entries) => entries.values().cloned().collect(),
            Err(_) => return,
        };
        for entry in entries {
            // A create or start still in setup ends with the process; its children are killed
            // on drop.
            let Ok(mut entry) =
                tokio::time::timeout(std::time::Duration::from_secs(5), entry.lock()).await
            else {
                tracing::warn!("environment operation still running at shutdown; not waiting");
                continue;
            };
            if entry.running.is_empty() {
                continue;
            }
            self.stop_services(&mut entry).await;
            entry.record.state = EnvironmentState::Stopped;
            if let Err(error) = self.save(&entry.record) {
                tracing::warn!(%error, id = %entry.record.id, "cannot save stopped environment");
            }
        }
    }

    async fn start_services(&self, entry: &mut Entry, spec: &Spec) -> Result<()> {
        let mut ports = Vec::with_capacity(spec.services.len());
        for service in &spec.services {
            ports.push(match service.port {
                PortRequest::Auto => process::free_port()?,
                PortRequest::Fixed(port) => port,
            });
        }
        for (service, port) in spec.services.iter().zip(&ports) {
            if let Some(record) = entry
                .record
                .services
                .iter_mut()
                .find(|s| s.name == service.name)
            {
                record.port = Some(*port);
            }
        }
        for (service, port) in spec.services.iter().zip(ports) {
            let log = process::log_path(&self.dir(&entry.record.id), &service.name);
            let mut running = process::start(process::Launch {
                run: &service.run,
                worktree: &entry.record.worktree,
                log: &log,
                env: environment_vars(&entry.record, Some(port)),
            })?;
            let ready = process::wait_ready(
                &mut running,
                port,
                service.ready_http.as_deref(),
                service.ready_timeout,
                &log,
            )
            .await;
            entry.running.insert(service.name.clone(), running);
            ready.map_err(|error| {
                AppError::Validation(format!("service {}: {error}", service.name))
            })?;
            if let Some(record) = entry
                .record
                .services
                .iter_mut()
                .find(|s| s.name == service.name)
            {
                record.running = true;
            }
        }
        Ok(())
    }

    async fn stop_services(&self, entry: &mut Entry) {
        self.set_route(&entry.record.id, None);
        for (_, mut running) in entry.running.drain() {
            process::stop_group(running.pgid, &mut running.child).await;
        }
        for service in &mut entry.record.services {
            service.running = false;
        }
    }

    fn settle(&self, entry: &mut Entry, outcome: Result<()>) -> Result<EnvironmentRecord> {
        match outcome {
            Ok(()) => {
                entry.record.state = EnvironmentState::Ready;
                entry.record.error = None;
                let primary = entry
                    .record
                    .services
                    .iter()
                    .find(|s| s.primary)
                    .and_then(|s| s.port);
                self.set_route(&entry.record.id, primary);
                self.save(&entry.record)?;
                Ok(entry.record.clone())
            }
            Err(error) => {
                entry.record.state = EnvironmentState::Failed;
                entry.record.error = Some(error.to_string());
                for service in &mut entry.record.services {
                    service.running = false;
                }
                let running: Vec<_> = entry.running.drain().collect();
                self.set_route(&entry.record.id, None);
                tokio::spawn(async move {
                    for (_, mut running) in running {
                        process::stop_group(running.pgid, &mut running.child).await;
                    }
                });
                self.save(&entry.record)?;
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
