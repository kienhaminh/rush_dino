use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfileSummary {
    pub id: String,
    pub name: String,
    pub provider_kind: String,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub default_model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCredits {
    pub has_credits: bool,
    pub unlimited: bool,
    #[serde(default)]
    pub balance: Option<f64>,
    #[serde(default)]
    pub used: Option<f64>,
    #[serde(default)]
    pub limit: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
}

impl QuotaCredits {
    pub fn has_available_credits(&self) -> bool {
        if self.unlimited {
            return true;
        }
        if let Some(balance) = self.balance
            && balance.is_finite()
        {
            return balance > 0.0;
        }
        self.has_credits
    }

    pub fn remaining_percent(&self) -> Option<f64> {
        let limit = self.limit?;
        let balance = self.balance?;
        if !limit.is_finite() || limit <= 0.0 || !balance.is_finite() || balance < 0.0 {
            return None;
        }
        Some(((balance / limit) * 100.0).clamp(0.0, 100.0))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    #[serde(default)]
    pub window_duration_mins: Option<i64>,
    #[serde(default)]
    pub resets_at: Option<String>,
}

impl QuotaWindow {
    pub fn remaining_percent(&self) -> Option<f64> {
        if !self.used_percent.is_finite() {
            return None;
        }
        Some((100.0 - self.used_percent).clamp(0.0, 100.0))
    }

    pub fn is_weekly(&self) -> bool {
        self.id == "anthropic.seven_day"
            || self.id == "codex.secondary"
            || self.window_duration_mins == Some(10080)
    }

    pub fn is_five_hour(&self) -> bool {
        self.id == "anthropic.five_hour"
            || (self.id.starts_with("codex.") && self.window_duration_mins == Some(300))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionMetrics {
    pub profile_id: String,
    pub profile_name: String,
    pub provider: String,
    #[serde(default)]
    pub plan_type: Option<String>,
    pub status: String,
    #[serde(default)]
    pub observed_at: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub windows: Vec<QuotaWindow>,
    #[serde(default)]
    pub credits: Option<QuotaCredits>,
}

impl SubscriptionMetrics {
    pub fn is_available_or_stale(&self) -> bool {
        matches!(self.status.as_str(), "available" | "stale")
    }

    /// True when status is available/stale, credits remain, and the weekly window is >= 100% used.
    pub fn is_using_credits(&self) -> bool {
        if !self.is_available_or_stale() {
            return false;
        }
        let Some(credits) = &self.credits else {
            return false;
        };
        if !credits.has_available_credits() {
            return false;
        }
        self.windows.iter().any(|window| {
            window.is_weekly() && window.used_percent.is_finite() && window.used_percent >= 100.0
        })
    }

    /// Remaining percentage of the most constrained quota window.
    pub fn min_remaining_percent(&self) -> Option<f64> {
        if !self.is_available_or_stale() || self.windows.is_empty() {
            return None;
        }
        let mut min_rem = 100.0_f64;
        for window in &self.windows {
            let rem = window.remaining_percent()?;
            min_rem = min_rem.min(rem);
        }
        Some(min_rem.clamp(0.0, 100.0))
    }

    /// `(five_hour_remaining, weekly_remaining)` when both windows are present.
    pub fn split_quota(&self) -> Option<(f64, f64)> {
        if !self.is_available_or_stale() {
            return None;
        }
        let five = self
            .windows
            .iter()
            .find(|w| w.is_five_hour())
            .and_then(QuotaWindow::remaining_percent)?;
        let weekly = self
            .windows
            .iter()
            .find(|w| w.is_weekly())
            .and_then(QuotaWindow::remaining_percent)?;
        Some((five, weekly))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalCliSummary {
    pub id: String,
    pub binary: String,
    pub available: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub usage_hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCapabilitiesResponse {
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub effective_profile_id: Option<String>,
    #[serde(default)]
    pub local_clis: Vec<LocalCliSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliModelEntry {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliProviderStatus {
    pub id: String,
    pub name: String,
    pub binary: String,
    pub installed: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub auth_state: String,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    pub login_command: String,
    /// The vendor's official install command, the script the server's Install runs; none
    /// where the server cannot install (Windows).
    #[serde(default)]
    pub install_command: Option<String>,
    /// The vendor's page on installing and signing in to it.
    #[serde(default)]
    pub install_guide: Option<String>,
    /// The server can run its sign-in and hand back the page to open.
    #[serde(default)]
    pub sign_in_from_app: bool,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub models: Vec<CliModelEntry>,
    pub observed_at: String,
}

/// A CLI's own sign-in the server runs (`POST /api/providers/clis/:cli/sign-in`, then `GET
/// /api/providers/clis/setup/:id` until it ends), for CLIs that print the page to open instead
/// of needing a browser where they run: Codex shows a code to type there, Claude Code's page
/// shows a code to paste back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSignInSession {
    pub id: String,
    pub cli: String,
    /// `running`, `waiting`, `done`, `failed` or `cancelled`.
    pub state: String,
    /// The sign-in page to open.
    #[serde(default)]
    pub url: Option<String>,
    /// The one-time code to type on that page.
    #[serde(default)]
    pub code: Option<String>,
    /// The page shows a code to paste back.
    #[serde(default)]
    pub asks_for_code: bool,
    /// What it is doing now, or why it failed.
    #[serde(default)]
    pub message: Option<String>,
}

impl CliSignInSession {
    pub fn finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "failed" | "cancelled")
    }
}
