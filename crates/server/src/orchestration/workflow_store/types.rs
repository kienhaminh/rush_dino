use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A resource reservation requested before a planner or child process is launched.
#[derive(Clone, Debug, PartialEq)]
pub struct ReservationRequest {
    pub reservation_id: String,
    pub kind: String,
    pub tokens: u64,
    pub estimated_cost_usd: Option<f64>,
    pub process_slots: u32,
    pub planning: bool,
    pub deadline: DateTime<Utc>,
}

/// Positive evidence that the reserved operation never launched or caused an external effect.
/// This type is internal to the trusted orchestration service, never accepted from HTTP input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoLaunchProof {
    LaunchIntentNeverCommitted,
    PreSpawnValidationProvedNoChild,
    SpawnFailureProvedNoChild,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ReservationSettlement {
    /// A trusted launch barrier proved there was no launch. Attempt counters remain charged.
    NoLaunch { proof: NoLaunchProof },
    /// The operation is still potentially live or has an unresolved external effect.
    Unknown,
    /// Completion/reaping is proven; missing usage remains held against its hard budget.
    Finished {
        actual_tokens: Option<u64>,
        actual_cost_usd: Option<f64>,
    },
}

/// Durable reservation state returned by reserve/settle for idempotent callers.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetReservation {
    pub reservation_id: String,
    pub kind: String,
    pub status: String,
    pub planning: bool,
    pub tokens_reserved: u64,
    pub estimated_cost_usd: Option<f64>,
    pub process_slots: u32,
    pub deadline: DateTime<Utc>,
    pub launched: Option<bool>,
    pub actual_tokens: Option<u64>,
    pub actual_cost_usd: Option<f64>,
}
