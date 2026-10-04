use serde::{Deserialize, Serialize};

/// Categories of actions a trust level covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionCategory {
    Bash,
    Network,
    FsRead,
    FsWrite,
}

/// How freely an agent may act in a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustLevel {
    /// L0: Every action requires user approval.
    Untrusted = 0,
    /// L1: Auto-approve if pattern matches a previously approved pattern.
    Supervised = 1,
    /// L2: Auto-approve everything in this category.
    Trusted = 2,
}

/// Where the content of a command came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTag {
    LocalFile,
    UserInput,
    ExternalWeb,
    ExternalApi,
    ExternalEmail,
    ShellExternal,
}

/// Types of secrets detected by PatternRegistry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretType {
    PrivateKey,
    ApiKey,
    Password,
    CreditCard,
    Ssn,
    Pii,
    Custom(String),
}

/// How much of the detected patterns the redaction removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensitivity {
    /// Redact all detected patterns, no exceptions.
    Strict,
    /// Redact keys, tokens, passwords. Skip PII.
    #[default]
    Standard,
    /// Only redact private keys and high-confidence secrets.
    Relaxed,
}
