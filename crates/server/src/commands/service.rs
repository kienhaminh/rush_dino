//! The command service: its parts, startup recovery and the agent principal.
use std::{collections::HashMap, sync::Arc};

use rushdino_common::commands::Catalog;
use sqlx::Row;

use super::{
    artifact, catalog_commands, environment, events, files, machine, process, project,
    reconciliation, script, system_commands, task, verify, workflow, workspace, ArtifactStore,
    Backends, Caller, CommandHandler, Observations, Registry, TaskStore, AGENT_CAPABILITIES,
};

/// Runtime facts the system commands report.
pub struct RuntimeFacts {
    pub started_at: String,
    pub listen: String,
    pub kill_switch: Arc<rushdino_agent::safety::KillSwitch>,
    /// Runtime state no file command may expose, even inside a project root.
    pub protected_dirs: Vec<std::path::PathBuf>,
    /// Where `workspace.isolate` creates task-owned workspaces.
    pub workspaces_dir: std::path::PathBuf,
    /// The home folder `machine.*` measures and cleans.
    pub machine_home: std::path::PathBuf,
    /// The folder `machine.scan` walks: the data volume on macOS.
    pub machine_scan_root: std::path::PathBuf,
    /// Persistent snapshot file for the last whole-disk scan.
    pub machine_snapshot_path: Option<std::path::PathBuf>,
    /// The data folder the Project Library index lives in.
    pub data_dir: std::path::PathBuf,
}

pub struct CommandService {
    pub(super) registry: Registry,
    pub(super) runtime: RuntimeFacts,
    pub(super) tasks: TaskStore,
    pub(super) artifacts: ArtifactStore,
    pub(super) processes: Arc<process::ProcessService>,
    pub(super) observations: Observations,
    pub(super) notices: tokio::sync::broadcast::Sender<events::EventNotice>,
    pub(super) workflow_agents: std::sync::OnceLock<Arc<dyn super::WorkflowAgents>>,
    pub(super) management_runtime:
        std::sync::OnceLock<std::sync::Weak<crate::runtime_state::RuntimeState>>,
    pub(super) environments: std::sync::OnceLock<Arc<crate::environments::EnvironmentService>>,
    pub(super) workflow_cancellations:
        Arc<std::sync::Mutex<HashMap<String, tokio::sync::watch::Sender<bool>>>>,
}

impl CommandService {
    pub fn new(
        runtime: RuntimeFacts,
        pool: Arc<sqlx::SqlitePool>,
        artifacts: ArtifactStore,
        processes: process::ProcessService,
    ) -> rushdino_common::Result<Self> {
        let scanner = machine::DiskScanner::new(
            runtime.machine_scan_root.clone(),
            runtime.machine_snapshot_path.clone(),
        );
        let handlers: Vec<Arc<dyn CommandHandler>> = vec![
            Arc::new(catalog_commands::List),
            Arc::new(catalog_commands::Describe),
            Arc::new(system_commands::Health),
            Arc::new(system_commands::Status),
            Arc::new(super::management::Command("task.list")),
            Arc::new(super::management::Command("task.get")),
            Arc::new(super::management::Command("task.create")),
            Arc::new(super::management::Command("task.update")),
            Arc::new(super::management::Command("task.delete")),
            Arc::new(super::management::Command("task.start")),
            Arc::new(super::management::Command("task.resume")),
            Arc::new(super::management::Command("task.cancel")),
            Arc::new(super::management::Command("run.start")),
            Arc::new(super::management::Command("run.get")),
            Arc::new(super::management::Command("run.wait")),
            Arc::new(machine::Status),
            Arc::new(machine::Cleanup),
            Arc::new(machine::Usage(scanner.clone())),
            Arc::new(machine::Scan(scanner)),
            Arc::new(project::List),
            Arc::new(project::Get),
            Arc::new(project::FolderList),
            Arc::new(project::FolderLink),
            Arc::new(project::FolderUnlink),
            Arc::new(task::commands::Task),
            Arc::new(artifact::commands::Put),
            Arc::new(artifact::commands::Get),
            Arc::new(artifact::commands::List),
            Arc::new(files::Find),
            Arc::new(files::Search),
            Arc::new(files::Read),
            Arc::new(files::Write),
            Arc::new(files::Patch),
            Arc::new(workspace::commands::Status),
            Arc::new(workspace::commands::Diff),
            Arc::new(workspace::isolate::Isolate),
            Arc::new(workspace::integrate::Integrate),
            Arc::new(process::commands::Launch),
            Arc::new(script::commands::Script),
            Arc::new(workflow::AgentRun),
            Arc::new(environment::Create),
            Arc::new(environment::Get),
            Arc::new(environment::Probe),
            Arc::new(environment::Release),
            Arc::new(process::commands::Get),
            Arc::new(process::commands::Wait),
            Arc::new(process::commands::Input),
            Arc::new(process::commands::Cancel),
            Arc::new(reconciliation::Reconcile),
            Arc::new(verify::Verify),
        ];
        let registry = Registry::build(
            Arc::new(Catalog::compiled().clone()),
            handlers,
            Backends::qualified(&processes.backend),
        )
        .map_err(rushdino_common::AppError::Agent)?;
        Ok(Self {
            registry,
            runtime,
            tasks: TaskStore::new(pool),
            artifacts,
            processes: Arc::new(processes),
            observations: Observations::default(),
            notices: tokio::sync::broadcast::channel(256).0,
            workflow_agents: std::sync::OnceLock::new(),
            management_runtime: std::sync::OnceLock::new(),
            environments: std::sync::OnceLock::new(),
            workflow_cancellations: Arc::new(std::sync::Mutex::new(HashMap::new())),
        })
    }

    /// Attaches the agent runtime `agent.run` sessions use.
    pub(crate) fn set_management_runtime(
        &self,
        runtime: std::sync::Weak<crate::runtime_state::RuntimeState>,
    ) {
        let _ = self.management_runtime.set(runtime);
    }

    /// Attaches the agent runtime `agent.run` sessions use.
    pub(crate) fn set_workflow_agents(&self, agents: Arc<dyn super::WorkflowAgents>) {
        let _ = self.workflow_agents.set(agents);
    }

    /// Attaches the runnable environments `environment.*` commands and environment-bound
    /// agent sessions use.
    pub(crate) fn set_environments(
        &self,
        environments: Arc<crate::environments::EnvironmentService>,
    ) {
        let _ = self.environments.set(environments);
    }

    pub fn tasks(&self) -> &TaskStore {
        &self.tasks
    }

    /// Revokes credentials issued before this start and settles executions
    /// a previous server left unacknowledged before any new launch is
    /// admitted, then keeps every stop trigger enforced and every open
    /// recovery's evidence pinned.
    pub async fn recover_executions(self: &Arc<Self>) {
        self.processes.attach(Arc::downgrade(self));
        match self.tasks.revoke_credentials().await {
            Ok(revoked) => tracing::info!(revoked, "pre-start task credentials revoked"),
            Err(error) => tracing::error!(%error, "task credentials were not revoked"),
        }
        self.processes.recover().await;
        if let Err(error) = self.recover_workflow_scripts().await {
            tracing::error!(%error, "workflow script bindings were not fully recovered");
        }
        self.start_stop_sweeper();
        self.start_recovery_pins();
    }

    /// Settles integrations a previous server left applying, from the
    /// target's bytes, before any new request is admitted.
    pub async fn recover_integrations(&self) {
        match workspace::journal::recover(
            self.tasks.shared_pool(),
            &self.tasks,
            &self.runtime.protected_dirs,
        )
        .await
        {
            Ok(0) => {}
            Ok(count) => tracing::warn!(count, "recovered interrupted workspace integrations"),
            Err(error) => tracing::error!(%error, "workspace integration recovery failed"),
        }
    }

    /// A run bound to a command task reaches processes only through
    /// `exec.process`.
    pub async fn run_is_command_task(&self, run_id: &str) -> rushdino_common::Result<bool> {
        Ok(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM command_tasks WHERE run_id = ?")
                .bind(run_id)
                .fetch_one(self.tasks.pool())
                .await?
                > 0,
        )
    }

    /// Sweeps artifact residue before the server serves, then keeps
    /// enforcing retention in the background.
    pub async fn start_artifact_retention(self: &Arc<Self>) {
        match self.artifacts.sweep(true).await {
            Ok(report) => tracing::info!(%report, "artifact sweep finished"),
            Err(error) => tracing::warn!(%error, "artifact sweep failed"),
        }
        let service = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60 * 60)).await;
                if let Err(error) = service.artifacts.sweep(false).await {
                    tracing::warn!(%error, "artifact sweep failed");
                }
            }
        });
    }

    /// The principal of a CLI call an agent makes (ADR 0045): attributed to its run's persisted
    /// Project binding when present, which must be the run's conversation, else to its
    /// conversation's Project, else to the Project it names. A non-delegated agent in a Project works inside its run's command
    /// task; a delegated one or a background session holds only catalog and system reads.
    pub async fn agent_principal(
        &self,
        agent: &rushdino_agent::caller::Caller,
    ) -> rushdino_common::Result<Caller> {
        let run_id = agent.run.clone().unwrap_or_default();
        let conversation = agent.conversation.as_deref();
        let run_project = match agent.run.as_deref() {
            Some(run_id) => sqlx::query(
                "SELECT p.project_id,p.origin_conversation_id,r.conversation_id AS run_conversation_id,r.source \
                 FROM runtime_runs r LEFT JOIN runtime_run_projects p ON p.run_id=r.id WHERE r.id=?",
            )
            .bind(run_id)
            .fetch_optional(self.tasks.pool())
            .await?,
            None => None,
        };
        let bound = match &run_project {
            Some(row) => match row.get::<Option<String>, _>("project_id") {
                Some(project) => {
                    let origin: Option<String> = row.get("origin_conversation_id");
                    let run_conversation: Option<String> = row.get("run_conversation_id");
                    if origin.as_deref() != conversation
                        && run_conversation.as_deref() != conversation
                    {
                        return Err(rushdino_common::AppError::Validation(
                            "command requires the bound Project run conversation".into(),
                        ));
                    }
                    Some(Some(project))
                }
                None if matches!(
                    row.get::<Option<String>, _>("source").as_deref(),
                    Some("project_pm" | "project_main")
                ) =>
                {
                    return Err(rushdino_common::AppError::Validation(
                        "Project run has no persisted Project binding".into(),
                    ));
                }
                None => None,
            },
            None => None,
        };
        let project_id = match bound {
            Some(project) => project,
            None => match conversation {
                Some(conversation) => {
                    sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
                        .bind(conversation)
                        .fetch_optional(self.tasks.pool())
                        .await?
                        .flatten()
                }
                None => None,
            }
            .or_else(|| agent.project.clone()),
        };
        let reads_only = agent.delegated() || agent.reads_only();
        let task = match (&project_id, conversation, &agent.run, reads_only) {
            (Some(project), Some(conversation), Some(run_id), false) => {
                let catalog = self.registry.catalog();
                Some(
                    self.tasks
                        .for_run(
                            run_id,
                            conversation,
                            project,
                            &AGENT_CAPABILITIES,
                            (catalog.catalog_version, catalog.hash()),
                        )
                        .await?,
                )
            }
            _ => None,
        };
        let mut identity = agent.clone();
        identity.project = project_id.clone();
        Ok(Caller::AgentRun {
            identity: Box::new(identity),
            run_id,
            tool_call_id: "cli".to_owned(),
            reads_only,
            project_id,
            task,
            trace: agent
                .trace_parent()
                .map(|(trace, span)| (trace.to_owned(), span.to_owned())),
        })
    }
}
