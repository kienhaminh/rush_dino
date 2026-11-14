//! The authenticated principal behind an invocation and the capabilities it holds.
const AGENT_CAPABILITIES: [&str; 2] = ["catalog.read", "system.read"];

/// The authenticated principal behind an invocation, derived from the
/// transport or broker context.
#[derive(Debug, Clone)]
pub enum Caller {
    Operator,
    AgentRun {
        identity: Box<rushdino_agent::caller::Caller>,
        run_id: String,
        tool_call_id: String,
        trace: Option<(String, String)>,
    },
}

impl Caller {
    pub(super) fn sees(&self, contract: &rushdino_common::commands::CommandContract) -> bool {
        (matches!(self, Self::Operator)
            || contract.audience == rushdino_common::commands::Audience::Task)
            && contract
                .required_capabilities
                .iter()
                .all(|capability| self.holds(capability))
    }

    pub(super) fn holds(&self, capability: &str) -> bool {
        if matches!(capability, "run.read" | "run.start") {
            return match self {
                Self::Operator => true,
                Self::AgentRun { identity, .. } => match capability {
                    "run.read" => true,
                    "run.start" => identity.is_main(),
                    _ => false,
                },
            };
        }
        match self {
            Self::Operator => true,
            Self::AgentRun { .. } => AGENT_CAPABILITIES.contains(&capability),
        }
    }

    pub(super) fn domain_caller(&self) -> Option<&rushdino_agent::caller::Caller> {
        match self {
            Self::Operator => None,
            Self::AgentRun { identity, .. } => Some(identity),
        }
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::AgentRun { .. } => "agent",
        }
    }
}
