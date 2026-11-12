//! The authenticated principal behind an invocation and the capabilities it holds.
use super::TaskBinding;

pub(crate) const AGENT_CAPABILITIES: [&str; 16] = [
    "catalog.read",
    "system.read",
    "project.read",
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
/// What a delegated agent or a background session holds: catalog and system reads.
const READ_CAPABILITIES: [&str; 2] = ["catalog.read", "system.read"];
/// Changing a Project's folders widens what its tasks reach, so only an
/// agent run outside any task holds these; no task grant carries them.
const FOLDER_CAPABILITIES: [&str; 2] = ["project.folder.link", "project.folder.unlink"];

/// The authenticated principal behind an invocation, derived from the
/// transport or broker context.
#[derive(Debug, Clone)]
pub enum Caller {
    Operator,
    AgentRun {
        identity: Box<rushdino_agent::caller::Caller>,
        run_id: String,
        tool_call_id: String,
        /// A delegated agent or a background session (ADR 0006, 0013): it holds only reads.
        reads_only: bool,
        project_id: Option<String>,
        task: Option<TaskBinding>,
        trace: Option<(String, String)>,
    },
    Task(TaskBinding),
}

impl Caller {
    pub(super) fn sees(
        &self,
        contract: &rushdino_common::commands::CommandContract,
        task: Option<&TaskBinding>,
    ) -> bool {
        (matches!(self, Self::Operator) && task.is_none()
            || contract.audience == rushdino_common::commands::Audience::Task)
            && contract.required_capabilities.iter().all(|capability| {
                self.holds(capability)
                    && (contract.domain_owned()
                        || task.is_none_or(|task| task.grant.holds(capability)))
            })
    }

    pub(super) fn holds(&self, capability: &str) -> bool {
        if matches!(
            capability,
            "task.read" | "task.control" | "run.read" | "run.start"
        ) {
            return match self {
                Self::Operator => true,
                Self::Task(_) => false,
                Self::AgentRun { identity, .. } => match capability {
                    "task.read" | "run.read" => true,
                    "task.control" => !identity.delegated() && !identity.reads_only(),
                    "run.start" => identity.is_main(),
                    _ => false,
                },
            };
        }
        match self {
            Self::Operator | Self::Task(_) => true,
            Self::AgentRun {
                reads_only: false, ..
            } => {
                AGENT_CAPABILITIES.contains(&capability)
                    || FOLDER_CAPABILITIES.contains(&capability)
            }
            Self::AgentRun {
                reads_only: true, ..
            } => READ_CAPABILITIES.contains(&capability),
        }
    }

    pub(super) fn domain_caller(
        &self,
    ) -> Result<Option<&rushdino_agent::caller::Caller>, rushdino_common::commands::CommandError>
    {
        match self {
            Self::Operator => Ok(None),
            Self::AgentRun { identity, .. } => Ok(Some(identity)),
            Self::Task(_) => Err(rushdino_common::commands::CommandError::new(
                rushdino_common::commands::ErrorCode::CapabilityDenied,
                "a command-task credential is not a product management identity",
            )),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::AgentRun { .. } => "agent",
            Self::Task(_) => "task",
        }
    }

    /// The trace and span an agent tool call runs under.
    pub(super) fn trace_parent(&self) -> Option<(&str, &str)> {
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
