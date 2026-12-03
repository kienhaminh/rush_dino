//! The command service: its parts and the agent principal.
use std::sync::Arc;

use rushdino_common::commands::Catalog;
use rushdino_security::SecretRedactor;

use super::{
    catalog_commands, management::ManagementRuntime, redaction::Redactor, system_commands,
    CommandHandler, Registry,
};
use crate::{operator::OperatorIdentity, runtime_state::RuntimeState};

/// Runtime facts the system commands report.
pub(crate) struct RuntimeFacts {
    pub started_at: String,
    pub listen: String,
}

pub(crate) struct CommandService {
    pub(super) registry: Registry,
    pub(super) runtime: RuntimeFacts,
    pub(super) redactor: Redactor,
    pub(super) management_runtime: ManagementRuntime,
}

impl CommandService {
    pub(crate) fn new(
        runtime_facts: RuntimeFacts,
        runtime: Arc<RuntimeState>,
        operator: Arc<OperatorIdentity>,
        redactor: Arc<SecretRedactor>,
    ) -> rushdino_common::Result<Self> {
        let handlers: Vec<Arc<dyn CommandHandler>> = vec![
            Arc::new(catalog_commands::List),
            Arc::new(catalog_commands::Describe),
            Arc::new(system_commands::Health),
            Arc::new(system_commands::Status),
            Arc::new(super::management::Command("run.start")),
            Arc::new(super::management::Command("run.get")),
            Arc::new(super::management::Command("run.wait")),
        ];
        let registry = Registry::build(Arc::new(Catalog::compiled().clone()), handlers)
            .map_err(rushdino_common::AppError::Agent)?;
        Ok(Self {
            registry,
            runtime: runtime_facts,
            redactor: Redactor::from_shared(redactor),
            management_runtime: ManagementRuntime { runtime, operator },
        })
    }
}
