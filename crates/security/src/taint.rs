/// Taint level for data flowing through the agent.
///
/// Propagation rule: when combining tainted values, use the maximum (highest) taint level.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum TaintLevel {
    /// Data originating entirely from trusted internal sources.
    #[default]
    Clean,
    /// Data supplied directly by the end user (chat message, document path, etc.).
    UserInput,
    /// Data that matches suspicious patterns (partial prompt-injection signal).
    Suspicious,
    /// Data confirmed as malicious (high-confidence prompt injection or policy violation).
    Malicious,
}
