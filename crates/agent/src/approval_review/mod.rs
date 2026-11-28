//! Independent shell review. A persisted assessment authorizes only its captured action.
mod prompts;
mod reviewer;
mod scoring;

use std::{collections::BTreeMap, future::Future};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

pub use reviewer::Reviewer;

tokio::task_local! {
    pub(super) static TOOL_CALL_ID: String;
    pub(super) static OPERATION_ID: String;
}

pub(crate) async fn within_call<F: Future>(id: String, future: F) -> F::Output {
    TOOL_CALL_ID.scope(id, future).await
}

pub(crate) async fn within_operation<F: Future>(id: String, future: F) -> F::Output {
    OPERATION_ID.scope(id, future).await
}

pub struct ReviewInput<'a> {
    pub agent: &'a str,
    pub run_id: Option<&'a str>,
    pub task: &'a str,
    pub command: &'a str,
    pub workspace: &'a str,
    pub cwd: &'a str,
    pub scope: &'a str,
    pub reason: &'a str,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UserAuthorization {
    Unknown,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    Deny,
    NeedsApproval,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub risk_level: RiskLevel,
    pub user_authorization: UserAuthorization,
    pub outcome: Verdict,
    pub rationale: String,
    pub signals: DecisionSignals,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ChoiceSignal {
    pub choice: String,
    pub probabilities: BTreeMap<String, f64>,
    pub confidence: f64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct DecisionSignals {
    pub model: String,
    pub risk: ChoiceSignal,
    pub authorization: ChoiceSignal,
    pub effects_clear: f64,
    pub scope_match: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewFailure {
    MissingContext,
    RedactedContext,
    Unavailable,
    MissingCredential,
    InputTooLarge,
    Timeout,
    Provider,
    InvalidResponse,
    AuditUnavailable,
}

impl ReviewFailure {
    pub fn code(self) -> &'static str {
        match self {
            Self::MissingContext => "missing_context",
            Self::RedactedContext => "redacted_context",
            Self::Unavailable => "reviewer_unavailable",
            Self::MissingCredential => "typesafe_key_missing",
            Self::InputTooLarge => "input_too_large",
            Self::Timeout => "timeout",
            Self::Provider => "provider_error",
            Self::InvalidResponse => "invalid_response",
            Self::AuditUnavailable => "audit_unavailable",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum ReviewOutcome {
    Completed(Box<Assessment>),
    Failed(ReviewFailure),
}

/// Startup never promotes an unfinished review into an authorization.
pub async fn interrupt_pending(pool: &SqlitePool) -> rushdino_common::Result<()> {
    sqlx::query("UPDATE shell_reviews SET status='interrupted',failure='interrupted',completed_at=? WHERE status='pending'")
        .bind(Utc::now().to_rfc3339()).execute(pool).await?;
    Ok(())
}

#[cfg(test)]
#[path = "approval_review_tests.rs"]
mod tests;
