//! The command service: its parts and the agent principal.
use std::sync::Arc;

use rushdino_common::commands::Catalog;

use super::{
    catalog_commands, machine, redaction::Redactor, system_commands, Caller, CommandHandler,
    Registry,
};

/// Runtime facts the system commands report.
pub struct RuntimeFacts {
    pub started_at: String,
    pub listen: String,
    /// The home folder `machine.*` measures and cleans.
    pub machine_home: std::path::PathBuf,
    /// The folder `machine.scan` walks: the data volume on macOS.
    pub machine_scan_root: std::path::PathBuf,
    /// Persistent snapshot file for the last whole-disk scan.
    pub machine_snapshot_path: Option<std::path::PathBuf>,
}

pub struct CommandService {
    pub(super) registry: Registry,
    pub(super) runtime: RuntimeFacts,
    pub(super) redactor: Redactor,
    pub(super) management_runtime: std::sync::OnceLock<super::management::ManagementRuntime>,
}

impl CommandService {
    pub fn new(runtime: RuntimeFacts, secrets: Vec<String>) -> rushdino_common::Result<Self> {
        let scanner = machine::DiskScanner::new(
            runtime.machine_scan_root.clone(),
            runtime.machine_snapshot_path.clone(),
        );
        let handlers: Vec<Arc<dyn CommandHandler>> = vec![
            Arc::new(catalog_commands::List),
            Arc::new(catalog_commands::Describe),
            Arc::new(system_commands::Health),
            Arc::new(system_commands::Status),
            Arc::new(super::management::Command("run.start")),
            Arc::new(super::management::Command("run.get")),
            Arc::new(super::management::Command("run.wait")),
            Arc::new(machine::Status),
            Arc::new(machine::Cleanup),
            Arc::new(machine::Usage(scanner.clone())),
            Arc::new(machine::Scan(scanner)),
        ];
        let registry = Registry::build(Arc::new(Catalog::compiled().clone()), handlers)
            .map_err(rushdino_common::AppError::Agent)?;
        Ok(Self {
            registry,
            runtime,
            redactor: Redactor::new(secrets),
            management_runtime: std::sync::OnceLock::new(),
        })
    }

    /// Composes the Run adapters without coupling the chat runtime to the command service.
    pub(crate) fn set_management_runtime(
        &self,
        runtime: std::sync::Weak<crate::runtime_state::RuntimeState>,
        operator: std::sync::Weak<crate::operator::OperatorIdentity>,
    ) {
        let _ = self
            .management_runtime
            .set(super::management::ManagementRuntime { runtime, operator });
    }

    /// The principal of a CLI call an agent makes (ADR 0045).
    pub async fn agent_principal(
        &self,
        agent: &rushdino_agent::caller::Caller,
    ) -> rushdino_common::Result<Caller> {
        Ok(Caller::AgentRun {
            identity: Box::new(agent.clone()),
            run_id: agent.run.clone().unwrap_or_default(),
            tool_call_id: "cli".to_owned(),
            trace: agent
                .trace_parent()
                .map(|(trace, span)| (trace.to_owned(), span.to_owned())),
        })
    }
}
