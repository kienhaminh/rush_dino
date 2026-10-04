use serde::{Deserialize, Serialize};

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
