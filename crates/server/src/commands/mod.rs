//! Command admission shared by the HTTP routes, the CLI and the agent tool.
mod admission;
mod approval_commands;
pub(crate) mod approvals;
mod artifact_commands;
mod artifact_store;
mod catalog_commands;
mod channel;
mod checks;
pub mod events;
mod files;
pub(crate) mod http;
mod machine;
pub mod process;
mod process_commands;
mod process_stops;
mod reconciliation;
mod redaction;
mod script_commands;
mod scripts;
mod system_commands;
mod task_commands;
pub mod tasks;
mod verification;
mod verify_commands;
mod workspace_commands;
mod workspace_git;
mod workspace_integrate;
mod workspace_isolate;
mod workspace_journal;
mod workspace_state;
mod workspaces;

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

pub use artifact_store::ArtifactStore;
use async_trait::async_trait;
use rushdino_common::commands::{
    Audience, Catalog, CommandContract, CommandError, CommandRequest, CommandResult, Declared,
    Effect, ErrorCode, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use sqlx::Row;
pub use tasks::{TaskBinding, TaskStore};

const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
pub(crate) const AGENT_CAPABILITIES: [&str; 16] = [
    "catalog.read",
    "approval.request",
    "system.read",
    "exec.process",
    "execution.input",
    "execution.cancel",
    "execution.verify",
    "exec.script",
    "exec.task",
    "artifact.read",
    "artifact.write",
    "files.read",
    "files.write",
    "workspace.read",
    "workspace.isolate",
    "workspace.integrate",
];
const DELEGATED_CAPABILITIES: [&str; 2] = ["catalog.read", "system.read"];
/// Commands a verifying or verified task still answers.
const OBSERVE_AFTER_ADMISSION: [&str; 4] = [
    "execution.get",
    "execution.wait",
    "artifact.get",
    "artifact.list",
];

/// The authenticated principal behind an invocation, derived from the
/// transport or broker context.
#[derive(Debug, Clone)]
pub enum Caller {
    Operator,
    AgentRun {
        run_id: String,
        tool_call_id: String,
        delegated: bool,
        project_id: Option<String>,
        task: Option<TaskBinding>,
        trace: Option<(String, String)>,
    },
    Task(TaskBinding),
}

impl Caller {
    fn holds(&self, capability: &str) -> bool {
        match self {
            Self::Operator | Self::Task(_) => true,
            Self::AgentRun {
                delegated: false, ..
            } => AGENT_CAPABILITIES.contains(&capability),
            Self::AgentRun {
                delegated: true, ..
            } => DELEGATED_CAPABILITIES.contains(&capability),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::AgentRun { .. } => "agent",
            Self::Task(_) => "task",
        }
    }

    /// The trace and span an agent tool call runs under.
    fn trace_parent(&self) -> Option<(&str, &str)> {
        match self {
            Self::AgentRun {
                trace: Some((trace, span)),
                ..
            } => Some((trace, span)),
            _ => None,
        }
    }

    /// The task the caller itself is bound to, if any.
    pub(crate) fn own_task(&self) -> Option<&TaskBinding> {
        match self {
            Self::Operator => None,
            Self::AgentRun { task, .. } => task.as_ref(),
            Self::Task(binding) => Some(binding),
        }
    }
}

/// Backends whose confinement has been qualified in this runtime.
#[derive(Debug, Clone, Default)]
pub struct Backends {
    available: BTreeSet<String>,
}

impl Backends {
    /// Only backends that passed their qualification gate on this host. The
    /// script worker runs inside the verified Supervisor helper.
    pub fn qualified(process: &process::Backend) -> Self {
        Self {
            available: if process.available() {
                ["process_supervisor", "script_worker"]
                    .map(str::to_owned)
                    .into()
            } else {
                BTreeSet::new()
            },
        }
    }

    #[cfg(test)]
    pub fn unqualified() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn with_available(names: &[&str]) -> Self {
        Self {
            available: names.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn is_available(&self, name: &str) -> bool {
        self.available.contains(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Available,
    Reserved,
    BackendUnavailable,
}

impl Availability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Reserved => "reserved",
            Self::BackendUnavailable => "backend_unavailable",
        }
    }

    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Reserved => Some("command_unavailable"),
            Self::BackendUnavailable => Some("sandbox_unavailable"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Invocation<'a> {
    pub caller: &'a Caller,
    pub request_id: &'a str,
    pub task: Option<&'a TaskBinding>,
    pub registry: &'a Registry,
    pub runtime: &'a RuntimeFacts,
    pub tasks: &'a TaskStore,
    pub artifacts: &'a ArtifactStore,
    pub processes: &'a Arc<process::ProcessService>,
    pub approvals: &'a approvals::Approvals,
    /// The recorded invocation, once a task admitted it.
    pub invocation_id: Option<&'a str>,
    /// The request ID and payload digest a task admitted.
    pub request: Option<(&'a str, &'a str)>,
}

impl Invocation<'_> {
    /// Capabilities are the caller's, narrowed by the task grant it runs under.
    fn holds(&self, capability: &str) -> bool {
        self.caller.holds(capability) && self.task.is_none_or(|task| task.grant.holds(capability))
    }

    fn sees(&self, contract: &CommandContract) -> bool {
        (self.is_administrator() || contract.audience == Audience::Task)
            && contract
                .required_capabilities
                .iter()
                .all(|capability| self.holds(capability))
    }

    /// The operator acting outside any task.
    pub(crate) fn is_administrator(&self) -> bool {
        matches!(self.caller, Caller::Operator) && self.task.is_none()
    }

    fn trace(&self) -> Option<Value> {
        let mut trace = match self.caller {
            Caller::AgentRun {
                run_id,
                tool_call_id,
                project_id,
                ..
            } => json!({"runId": run_id, "toolCallId": tool_call_id, "projectId": project_id}),
            _ if self.task.is_none() => return None,
            _ => json!({}),
        };
        if let Some(task) = self.task {
            trace["taskId"] = json!(task.task_id);
            trace["projectId"] = json!(task.project_id);
        }
        trace["principal"] = json!(self.caller.label());
        Some(trace)
    }
}

#[async_trait]
pub trait CommandHandler: Send + Sync {
    fn command_id(&self) -> &'static str;
    fn contract_version(&self) -> u32;
    async fn run(&self, call: &Invocation<'_>, arguments: Value) -> Result<Value, CommandError>;

    /// Artifact references the result lists for `data`.
    fn artifacts(&self, _data: &Value) -> Vec<Value> {
        Vec::new()
    }

    /// The execution a result starts; such results are `accepted`.
    fn execution_id(&self, _data: &Value) -> Option<String> {
        None
    }

    /// Whether a mutation spends one of the task's admissions. Stopping
    /// work never does.
    fn needs_admission(&self) -> bool {
        true
    }

    /// Whether `data` describes an approval still waiting on the operator.
    fn awaiting_approval(&self, _data: &Value) -> bool {
        false
    }

    /// Whether `data` is a recorded result returned again.
    fn replayed(&self, _data: &Value) -> bool {
        false
    }
}

/// Compiled contracts paired with their handlers.
pub struct Registry {
    catalog: Arc<Catalog>,
    handlers: HashMap<String, Arc<dyn CommandHandler>>,
    backends: Backends,
}

impl Registry {
    pub fn build(
        catalog: Arc<Catalog>,
        handlers: Vec<Arc<dyn CommandHandler>>,
        backends: Backends,
    ) -> Result<Self, String> {
        let mut by_id: HashMap<String, Arc<dyn CommandHandler>> = HashMap::new();
        for handler in handlers {
            let id = handler.command_id();
            let contract = catalog
                .command(id)
                .ok_or_else(|| format!("handler {id} has no contract"))?;
            if contract.contract_version != handler.contract_version() {
                return Err(format!(
                    "handler {id} implements v{} but the contract is v{}",
                    handler.contract_version(),
                    contract.contract_version
                ));
            }
            if contract.declared == Declared::Reserved {
                return Err(format!("reserved command {id} cannot have a handler"));
            }
            if by_id.insert(id.to_owned(), handler).is_some() {
                return Err(format!("duplicate handler for {id}"));
            }
        }
        let registry = Self {
            catalog,
            handlers: by_id,
            backends,
        };
        for contract in &registry.catalog.commands {
            let executable = contract.declared == Declared::Delivered
                && contract
                    .backend
                    .as_deref()
                    .is_none_or(|backend| registry.backends.is_available(backend));
            if executable && !registry.handlers.contains_key(&contract.id) {
                return Err(format!(
                    "executable contract {} has no handler",
                    contract.id
                ));
            }
        }
        Ok(registry)
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn availability(&self, contract: &CommandContract) -> Availability {
        if contract.declared == Declared::Reserved {
            return Availability::Reserved;
        }
        match contract.backend.as_deref() {
            Some(backend) if !self.backends.is_available(backend) => {
                Availability::BackendUnavailable
            }
            _ => Availability::Available,
        }
    }

    pub fn visible<'a>(
        &'a self,
        call: &'a Invocation<'_>,
    ) -> impl Iterator<Item = &'a CommandContract> + 'a {
        self.catalog
            .commands
            .iter()
            .filter(move |contract| call.sees(contract))
    }

    /// Named backends and whether each can run commands now.
    pub fn backend_report(&self) -> Vec<Value> {
        let names: BTreeSet<&str> = self
            .catalog
            .commands
            .iter()
            .filter_map(|contract| contract.backend.as_deref())
            .collect();
        std::iter::once(json!({"name": "command_registry", "available": true, "reason": null}))
            .chain(names.into_iter().map(|name| {
                let available = self.backends.is_available(name);
                json!({
                    "name": name,
                    "available": available,
                    "reason": (!available).then_some("sandbox_unavailable"),
                })
            }))
            .collect()
    }
}

/// Runtime facts the system commands report.
pub struct RuntimeFacts {
    pub started_at: String,
    pub listen: String,
    pub hmac_auth: bool,
    pub kill_switch: Arc<rushdino_agent::safety::KillSwitch>,
    /// Runtime state no file command may expose, even inside a project root.
    pub protected_dirs: Vec<std::path::PathBuf>,
    /// Where `workspace.isolate` creates task-owned workspaces.
    pub workspaces_dir: std::path::PathBuf,
    /// The home folder `machine.*` measures and cleans.
    pub machine_home: std::path::PathBuf,
    /// The folder `machine.scan` walks: the data volume on macOS.
    pub machine_scan_root: std::path::PathBuf,
}

pub struct CommandService {
    registry: Registry,
    runtime: RuntimeFacts,
    tasks: TaskStore,
    artifacts: ArtifactStore,
    processes: Arc<process::ProcessService>,
    approvals: approvals::Approvals,
    observations: Observations,
    notices: tokio::sync::broadcast::Sender<events::EventNotice>,
}

/// Observations take no admission; this bounds how many distinct requests
/// one task may have in flight instead. Retries of an in-flight request ID
/// share its slot.
#[derive(Default)]
struct Observations {
    in_flight: InFlight,
}

type InFlight = Arc<std::sync::Mutex<HashMap<String, HashMap<String, usize>>>>;

struct ObservationSlot {
    in_flight: InFlight,
    task_id: String,
    request_id: String,
}

const OBSERVATIONS_IN_FLIGHT: usize = 4;

impl Observations {
    fn acquire(&self, task_id: &str, request_id: &str) -> Result<ObservationSlot, CommandError> {
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let requests = in_flight.entry(task_id.to_owned()).or_default();
        if !requests.contains_key(request_id) && requests.len() >= OBSERVATIONS_IN_FLIGHT {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "the task already has the maximum number of observations in flight",
            )
            .with_details(json!({
                "taskId": task_id,
                "limit": "observation_concurrency",
                "max": OBSERVATIONS_IN_FLIGHT,
            })));
        }
        *requests.entry(request_id.to_owned()).or_default() += 1;
        Ok(ObservationSlot {
            in_flight: self.in_flight.clone(),
            task_id: task_id.to_owned(),
            request_id: request_id.to_owned(),
        })
    }
}

impl Drop for ObservationSlot {
    fn drop(&mut self) {
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(requests) = in_flight.get_mut(&self.task_id) else {
            return;
        };
        if let Some(count) = requests.get_mut(&self.request_id) {
            *count -= 1;
            if *count == 0 {
                requests.remove(&self.request_id);
            }
        }
        if requests.is_empty() {
            in_flight.remove(&self.task_id);
        }
    }
}

impl CommandService {
    pub fn new(
        runtime: RuntimeFacts,
        pool: Arc<sqlx::SqlitePool>,
        artifacts: ArtifactStore,
        processes: process::ProcessService,
        approvals: approvals::Approvals,
    ) -> rushdino_common::Result<Self> {
        let scanner = machine::DiskScanner::new(runtime.machine_scan_root.clone());
        let handlers: Vec<Arc<dyn CommandHandler>> = vec![
            Arc::new(catalog_commands::List),
            Arc::new(catalog_commands::Describe),
            Arc::new(system_commands::Health),
            Arc::new(system_commands::Status),
            Arc::new(machine::Status),
            Arc::new(machine::Cleanup),
            Arc::new(machine::Usage(scanner.clone())),
            Arc::new(machine::Scan(scanner)),
            Arc::new(task_commands::Task),
            Arc::new(artifact_commands::Put),
            Arc::new(artifact_commands::Get),
            Arc::new(artifact_commands::List),
            Arc::new(files::Find),
            Arc::new(files::Search),
            Arc::new(files::Read),
            Arc::new(files::Write),
            Arc::new(files::Patch),
            Arc::new(workspace_commands::Status),
            Arc::new(workspace_commands::Diff),
            Arc::new(workspace_isolate::Isolate),
            Arc::new(workspace_integrate::Integrate),
            Arc::new(process_commands::Launch),
            Arc::new(script_commands::Script),
            Arc::new(process_commands::Get),
            Arc::new(process_commands::Wait),
            Arc::new(process_commands::Input),
            Arc::new(process_commands::Cancel),
            Arc::new(reconciliation::Reconcile),
            Arc::new(verify_commands::Verify),
            Arc::new(approval_commands::Request),
            Arc::new(approval_commands::Get),
            Arc::new(approval_commands::Resolve),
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
            approvals,
            observations: Observations::default(),
            notices: tokio::sync::broadcast::channel(256).0,
        })
    }

    pub fn tasks(&self) -> &TaskStore {
        &self.tasks
    }

    pub async fn pending_approvals(&self) -> Result<Vec<Value>, CommandError> {
        self.approvals.pending().await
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
        self.start_stop_sweeper();
        self.start_recovery_pins();
    }

    /// Settles integrations a previous server left applying, from the
    /// target's bytes, before any new request is admitted.
    pub async fn recover_integrations(&self) {
        match workspace_journal::recover(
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

    /// The agent principal, attributed to its persisted run Project when
    /// present, with conversation ownership retained for legacy runs.
    pub async fn agent_caller(
        &self,
        context: rushdino_agent::CommandCallContext,
    ) -> rushdino_common::Result<Caller> {
        let run_project = sqlx::query(
            "SELECT p.project_id,p.origin_conversation_id,r.conversation_id AS run_conversation_id,r.source \
             FROM runtime_runs r LEFT JOIN runtime_run_projects p ON p.run_id=r.id WHERE r.id=?",
        )
        .bind(&context.run_id)
        .fetch_optional(self.tasks.pool())
        .await?;
        let project_id: Option<String> = match run_project {
            Some(row) => match row.get::<Option<String>, _>("project_id") {
                Some(project) => {
                    let origin: Option<String> = row.get("origin_conversation_id");
                    let run_conversation: Option<String> = row.get("run_conversation_id");
                    let matches = origin.as_deref() == context.conversation_id.as_deref()
                        || run_conversation.as_deref() == context.conversation_id.as_deref();
                    if !matches {
                        return Err(rushdino_common::AppError::Validation(
                            "command requires the bound Project run conversation".into(),
                        ));
                    }
                    Some(project)
                }
                None if row.get::<Option<String>, _>("source").as_deref() == Some("project_pm") => {
                    return Err(rushdino_common::AppError::Validation(
                        "Project PM run has no persisted Project binding".into(),
                    ));
                }
                None => match &context.conversation_id {
                    Some(conversation) => {
                        sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
                            .bind(conversation)
                            .fetch_optional(self.tasks.pool())
                            .await?
                            .flatten()
                    }
                    None => None,
                },
            },
            None => match &context.conversation_id {
                Some(conversation) => {
                    sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
                        .bind(conversation)
                        .fetch_optional(self.tasks.pool())
                        .await?
                        .flatten()
                }
                None => None,
            },
        };
        let task = match (&project_id, &context.conversation_id, context.delegated) {
            (Some(project), Some(conversation), false) => {
                let catalog = self.registry.catalog();
                Some(
                    self.tasks
                        .for_run(
                            &context.run_id,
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
        Ok(Caller::AgentRun {
            run_id: context.run_id,
            tool_call_id: context.tool_call_id,
            delegated: context.delegated,
            project_id,
            task,
            trace: context.trace,
        })
    }

    /// Admit one request for `caller`; every failure is an envelope.
    pub async fn invoke(&self, caller: &Caller, request: Value) -> CommandResult {
        let command_id = request["commandId"].as_str().map(str::to_owned);
        let version = request["contractVersion"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok());
        let request_id = request["requestId"].as_str().map(str::to_owned);
        let parsed: CommandRequest = match serde_json::from_value(request) {
            Ok(parsed) => parsed,
            Err(error) => {
                return CommandResult::failed(
                    command_id,
                    version,
                    request_id,
                    CommandError::invalid(format!("invalid request envelope: {error}")),
                )
            }
        };
        let fail = |error| {
            CommandResult::failed(
                Some(parsed.command_id.clone()),
                Some(parsed.contract_version),
                Some(parsed.request_id.clone()),
                error,
            )
        };
        let access = if OBSERVE_AFTER_ADMISSION.contains(&parsed.command_id.as_str()) {
            tasks::Access::Observe
        } else {
            tasks::Access::Admit
        };
        let task = match self
            .bind_task(caller, parsed.task_id.as_deref(), access)
            .await
        {
            Ok(task) => task,
            Err(error) => return fail(error),
        };
        let call = Invocation {
            caller,
            request_id: &parsed.request_id,
            task: task.as_ref(),
            registry: &self.registry,
            runtime: &self.runtime,
            tasks: &self.tasks,
            artifacts: &self.artifacts,
            processes: &self.processes,
            approvals: &self.approvals,
            invocation_id: None,
            request: None,
        };
        let mut result = match self.admit(&call, &parsed).await {
            Ok(result) => result,
            Err(error) => {
                let mut result = fail(error);
                result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
                result
            }
        };
        if result.trace.is_none() {
            result.trace = call.trace();
        }
        self.artifacts.redactor().redact_result(&mut result);
        result
    }

    /// The task a request runs under: the caller's own, or one the operator
    /// names. A model or task can never name another task.
    pub(crate) async fn bind_task(
        &self,
        caller: &Caller,
        requested: Option<&str>,
        access: tasks::Access,
    ) -> Result<Option<TaskBinding>, CommandError> {
        let binding = match (caller.own_task(), requested) {
            (Some(own), Some(requested)) if own.task_id != requested => {
                return Err(tasks::task_not_found(requested))
            }
            (Some(own), _) => Some(own.clone()),
            (None, Some(requested)) if matches!(caller, Caller::Operator) => {
                Some(self.tasks.for_operator(requested).await?)
            }
            (None, Some(requested)) => return Err(tasks::task_not_found(requested)),
            (None, None) => None,
        };
        if let Some(binding) = &binding {
            self.tasks.check_live(binding, access).await?;
            if binding.catalog_hash != self.registry.catalog().hash() {
                return Err(CommandError::new(
                    ErrorCode::UnsupportedContractVersion,
                    "the task was admitted under another command catalog",
                )
                .with_details(json!({
                    "pinnedCatalogHash": binding.catalog_hash,
                    "runtimeCatalogHash": self.registry.catalog().hash(),
                })));
            }
        }
        Ok(binding)
    }

    /// Envelope checks shared by invocation and initial admission.
    fn validate_envelope(
        &self,
        contract: &CommandContract,
        request: &CommandRequest,
    ) -> Result<(), CommandError> {
        validate_request(request)?;
        self.validate_contract(contract, request)
    }

    fn validate_contract(
        &self,
        contract: &CommandContract,
        request: &CommandRequest,
    ) -> Result<(), CommandError> {
        if contract.contract_version != request.contract_version {
            return Err(unsupported_version(contract, request.contract_version));
        }
        match self.registry.availability(contract) {
            Availability::Available => Ok(()),
            Availability::Reserved => Err(CommandError::new(
                ErrorCode::CommandUnavailable,
                format!("{} is reserved and not executable", contract.id),
            )),
            Availability::BackendUnavailable => Err(CommandError::new(
                ErrorCode::SandboxUnavailable,
                format!(
                    "{} needs a confinement backend that is not qualified",
                    contract.id
                ),
            )
            .with_details(json!({"backend": contract.backend}))),
        }
    }
}

fn validate_request(request: &CommandRequest) -> Result<(), CommandError> {
    if request.protocol_version != PROTOCOL_VERSION {
        return Err(CommandError::new(
            ErrorCode::UnsupportedProtocolVersion,
            format!(
                "protocol version {} is not supported",
                request.protocol_version
            ),
        )
        .with_details(json!({"supported": [PROTOCOL_VERSION]})));
    }
    if request.request_id.trim().is_empty() || request.request_id.len() > MAX_REQUEST_ID_LEN {
        return Err(CommandError::invalid("requestId must be 1-128 characters"));
    }
    if !request.arguments.is_object() {
        return Err(CommandError::invalid("arguments must be a JSON object"));
    }
    if request.arguments.to_string().len() > MAX_ARGUMENT_BYTES {
        return Err(CommandError::new(
            ErrorCode::PayloadTooLarge,
            format!("arguments exceed {MAX_ARGUMENT_BYTES} bytes"),
        ));
    }
    Ok(())
}

impl CommandService {
    async fn admit(
        &self,
        call: &Invocation<'_>,
        request: &CommandRequest,
    ) -> Result<CommandResult, CommandError> {
        let digest = call.task.map(|task| {
            let mut scoped = request.clone();
            scoped.task_id = Some(task.task_id.clone());
            scoped.payload_digest()
        });
        if let (Some(task), Some(digest)) = (call.task, &digest) {
            if let Some(replay) = self
                .tasks
                .prior_invocation(&task.task_id, &request.request_id, digest)
                .await?
            {
                return Ok(replay);
            }
        }
        validate_request(request)?;
        let contract = self
            .registry
            .catalog()
            .command(&request.command_id)
            .filter(|contract| call.sees(contract))
            .ok_or_else(|| {
                CommandError::new(
                    ErrorCode::UnknownCommand,
                    format!("unknown command {}", request.command_id),
                )
            })?;
        self.validate_contract(contract, request)?;
        let handler = self.registry.handlers.get(&contract.id).ok_or_else(|| {
            CommandError::new(ErrorCode::ExecutionFailed, "command handler is missing")
        })?;
        let Some(task) = call.task else {
            let data = handler.run(call, request.arguments.clone()).await?;
            let mut result = bounded(call, contract, handler.as_ref(), request, data).await;
            result.invocation_id = Some(uuid::Uuid::new_v4().to_string());
            return Ok(result);
        };
        let observation = contract.effects == [Effect::Observation];
        if acts(contract) {
            self.tasks.check_continuable(&task.task_id).await?;
        }
        let digest = digest.unwrap_or_default();
        if let Some(pending) = self
            .approvals
            .gate(call, contract, handler.as_ref(), request, &digest)
            .await?
        {
            return Ok(pending);
        }
        let _slot = if observation {
            Some(
                self.observations
                    .acquire(&task.task_id, &request.request_id)?,
            )
        } else {
            None
        };
        execute(
            call,
            contract,
            handler.as_ref(),
            request,
            tasks::NewInvocation {
                task_id: &task.task_id,
                request_id: &request.request_id,
                command: (&contract.id, contract.contract_version),
                digest: &digest,
                principal: call.caller.label(),
                reserve: !observation && handler.needs_admission(),
                release: None,
                trace: call.caller.trace_parent(),
            },
        )
        .await
    }
}

/// Whether the command acts on the project or its processes; stopping is
/// never counted, so an interrupted task can always be stopped.
pub(crate) fn acts(contract: &CommandContract) -> bool {
    contract.id != "execution.cancel"
        && contract
            .effects
            .iter()
            .any(|e| matches!(e, Effect::ProcessExecution | Effect::ProjectModification))
}

/// Records one task invocation, runs it and settles its receipt.
pub(crate) async fn execute(
    call: &Invocation<'_>,
    contract: &CommandContract,
    handler: &dyn CommandHandler,
    request: &CommandRequest,
    new: tasks::NewInvocation<'_>,
) -> Result<CommandResult, CommandError> {
    let task_id = new.task_id;
    let digest = new.digest;
    let invocation = match call.tasks.begin_invocation(new).await? {
        tasks::Begin::Replay(result) => return Ok(*result),
        tasks::Begin::Fresh(invocation) => invocation,
    };
    let call = Invocation {
        invocation_id: Some(&invocation),
        request: Some((&request.request_id, digest)),
        ..*call
    };
    let mut result = match handler.run(&call, request.arguments.clone()).await {
        Ok(data) => bounded(&call, contract, handler, request, data).await,
        Err(error) => CommandResult::failed(
            Some(request.command_id.clone()),
            Some(request.contract_version),
            Some(request.request_id.clone()),
            error,
        ),
    };
    call.artifacts.redactor().redact_result(&mut result);
    result.invocation_id = Some(invocation.clone());
    result.trace = call.trace();
    call.tasks
        .settle_invocation(task_id, &request.request_id, &result)
        .await;
    Ok(result)
}

/// A succeeded result whose data fits the inline bound; larger data is
/// stored as a task artifact and referenced. Status and error stay inline.
async fn bounded(
    call: &Invocation<'_>,
    contract: &CommandContract,
    handler: &dyn CommandHandler,
    request: &CommandRequest,
    data: Value,
) -> CommandResult {
    let mut result = CommandResult::succeeded(request, Value::Null);
    result.artifacts = handler.artifacts(&data);
    if let Some(execution) = handler.execution_id(&data) {
        result.status = rushdino_common::commands::CommandStatus::Accepted;
        result.execution_id = Some(execution);
    }
    if handler.awaiting_approval(&data) {
        result.status = rushdino_common::commands::CommandStatus::AwaitingApproval;
    }
    result.replayed = handler.replayed(&data);
    result.truncated = data["truncated"] == Value::Bool(true);
    let size = data.to_string().len();
    if contract.scope == "artifact" || size <= call.artifacts.inline_max() {
        result.data = data;
        return result;
    }
    result.truncated = true;
    let (Some(task), Some(invocation)) = (call.task, call.invocation_id) else {
        result.data = json!({"truncated": true, "originalBytes": size, "artifact": null, "reason": "no_task"});
        return result;
    };
    let stored = call
        .artifacts
        .put(artifact_store::NewArtifact {
            task,
            invocation_id: invocation,
            producer: &contract.id,
            bytes: data.to_string().into_bytes(),
            mime_type: "application/json",
            encoding: artifact_store::Encoding::Utf8,
            display_name: Some(&format!("{} result", contract.id)),
        })
        .await;
    result.data = match stored {
        Ok(stored) => {
            let reference = artifact_store::reference(&stored.row);
            result.artifacts.push(reference.clone());
            json!({"truncated": true, "originalBytes": size, "artifact": reference})
        }
        Err(error) => json!({
            "truncated": true,
            "originalBytes": size,
            "artifact": null,
            "reason": error.code,
        }),
    };
    result
}

fn unsupported_version(contract: &CommandContract, requested: u32) -> CommandError {
    CommandError::new(
        ErrorCode::UnsupportedContractVersion,
        format!(
            "{} v{requested} is not supported; this runtime serves v{}",
            contract.id, contract.contract_version
        ),
    )
    .with_details(json!({"supported": [contract.contract_version]}))
}

/// Closed arguments: unknown fields and wrong types are invalid input.
fn parse_arguments<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T, CommandError> {
    serde_json::from_value(arguments)
        .map_err(|error| CommandError::invalid(format!("invalid arguments: {error}")))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
