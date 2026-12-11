use std::{sync::OnceLock, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::{redirect::Policy, Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use rushdino_common::{AppError, Result};

use crate::{
    anthropic::CLAUDE_CLI_USER_AGENT,
    openai::codex_responses::extract_account_id,
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
};

const OPENAI_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const ANTHROPIC_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionQuotaSnapshot {
    pub plan_type: Option<String>,
    pub windows: Vec<QuotaWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<QuotaCredits>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCredits {
    pub has_credits: bool,
    pub unlimited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_percent: f64,
    pub window_duration_mins: Option<i64>,
    pub resets_at: Option<String>,
}

fn quota_client() -> Result<Client> {
    static CLIENT: OnceLock<std::result::Result<Client, ()>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .redirect(Policy::none())
                .timeout(REQUEST_TIMEOUT)
                .build()
                .map_err(|_| ())
        })
        .clone()
        .map_err(|()| provider_error("subscription quota client could not be created"))
}

pub async fn fetch(config: &ProviderConfig) -> Result<SubscriptionQuotaSnapshot> {
    let client = quota_client()?;

    match config {
        ProviderConfig::OpenAI {
            auth: auth @ (OpenAIAuth::Codex { .. } | OpenAIAuth::CodexProfile { .. }),
            base_url,
            ..
        } => {
            let access_token = auth.oauth_token().await?;
            let account_id = extract_account_id(&access_token)
                .map_err(|_| provider_error("subscription quota account context is unavailable"))?;
            let response = client
                .get(openai_usage_url(base_url.as_deref()))
                .bearer_auth(access_token.trim())
                .header("chatgpt-account-id", account_id)
                .header("cache-control", "no-store")
                .send()
                .await
                .map_err(|_| provider_error("subscription quota request failed"))?;
            let payload = response_json(response).await?;
            snapshot_with_windows(parse_openai(&payload))
        }
        ProviderConfig::Anthropic {
            auth: auth @ (AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. }),
            base_url,
            ..
        } => {
            let access_token = auth.oauth_token().await?;
            let response = client
                .get(anthropic_usage_url(base_url.as_deref()))
                .bearer_auth(access_token)
                .header("anthropic-beta", "oauth-2025-04-20")
                .header("user-agent", CLAUDE_CLI_USER_AGENT)
                .header("x-app", "cli")
                .header("cache-control", "no-store")
                .send()
                .await
                .map_err(|_| provider_error("subscription quota request failed"))?;
            let payload = response_json(response).await?;
            snapshot_with_windows(parse_anthropic(&payload))
        }
        _ => Err(provider_error(
            "subscription quota is only available for OAuth providers",
        )),
    }
}

fn openai_usage_url(base_url: Option<&str>) -> String {
    let Some(base_url) = base_url
        .map(str::trim)
        .filter(|base_url| !base_url.is_empty())
    else {
        return OPENAI_USAGE_URL.to_owned();
    };
    let base_url = base_url.trim_end_matches('/');

    if base_url.eq_ignore_ascii_case("https://api.openai.com/v1") {
        OPENAI_USAGE_URL.to_owned()
    } else if base_url.ends_with("/wham/usage") {
        base_url.to_owned()
    } else if base_url.contains("/backend-api") {
        format!("{base_url}/wham/usage")
    } else {
        format!("{base_url}/api/codex/usage")
    }
}

fn anthropic_usage_url(base_url: Option<&str>) -> String {
    let Some(base_url) = base_url
        .map(str::trim)
        .filter(|base_url| !base_url.is_empty())
    else {
        return ANTHROPIC_USAGE_URL.to_owned();
    };
    let base_url = base_url.trim_end_matches('/');

    if base_url.ends_with("/api/oauth/usage") {
        base_url.to_owned()
    } else {
        format!("{base_url}/api/oauth/usage")
    }
}

async fn response_json(response: reqwest::Response) -> Result<Value> {
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(status));
    }
    response
        .json::<Value>()
        .await
        .map_err(|_| provider_error("subscription quota response is invalid"))
}

fn snapshot_with_windows(snapshot: SubscriptionQuotaSnapshot) -> Result<SubscriptionQuotaSnapshot> {
    if snapshot.windows.is_empty() && snapshot.credits.is_none() {
        Err(provider_error("subscription quota is unavailable"))
    } else {
        Ok(snapshot)
    }
}

fn parse_openai(payload: &Value) -> SubscriptionQuotaSnapshot {
    let mut snapshot = SubscriptionQuotaSnapshot {
        plan_type: string_field(payload, "plan_type"),
        windows: Vec::new(),
        credits: parse_openai_credits(payload),
    };

    append_openai_limit(
        &mut snapshot.windows,
        "codex",
        "Codex",
        payload.get("rate_limit"),
    );
    append_openai_limit(
        &mut snapshot.windows,
        "code_review",
        "Code review",
        payload.get("code_review_rate_limit"),
    );

    if let Some(additional_limits) = payload
        .get("additional_rate_limits")
        .and_then(Value::as_array)
    {
        for (index, limit) in additional_limits.iter().enumerate() {
            let feature = limit
                .get("metered_feature")
                .and_then(Value::as_str)
                .filter(|feature| !feature.is_empty())
                .or_else(|| {
                    limit
                        .get("limit_name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.is_empty())
                })
                .map(str::to_owned)
                .unwrap_or_else(|| format!("additional_{index}"));
            let label = limit
                .get("limit_name")
                .and_then(Value::as_str)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| title_case(&feature));
            append_openai_limit(
                &mut snapshot.windows,
                &feature,
                &label,
                limit.get("rate_limit"),
            );
        }
    }

    snapshot
}

fn append_openai_limit(
    windows: &mut Vec<QuotaWindow>,
    id: &str,
    label: &str,
    rate_limit: Option<&Value>,
) {
    let Some(rate_limit) = rate_limit else {
        return;
    };

    for (key, kind) in [
        ("primary_window", "primary"),
        ("secondary_window", "secondary"),
    ] {
        let Some(window) = rate_limit.get(key) else {
            continue;
        };
        let Some(used_percent) =
            window
                .get("used_percent")
                .and_then(Value::as_f64)
                .filter(|used_percent| {
                    used_percent.is_finite() && (0.0..=100.0).contains(used_percent)
                })
        else {
            continue;
        };
        let window_duration_mins = window
            .get("limit_window_seconds")
            .and_then(Value::as_i64)
            .filter(|seconds| *seconds > 0)
            .map(|seconds| seconds.saturating_add(59) / 60);
        let resets_at = window
            .get("reset_at")
            .and_then(Value::as_i64)
            .and_then(format_epoch);
        let period_label = window_duration_mins
            .map(duration_label)
            .unwrap_or_else(|| kind.to_owned());

        windows.push(QuotaWindow {
            id: format!("{id}.{kind}"),
            label: format!("{label} {period_label}"),
            used_percent,
            window_duration_mins,
            resets_at,
        });
    }
}

fn parse_anthropic(payload: &Value) -> SubscriptionQuotaSnapshot {
    let plan_type = ["plan_type", "subscription_type", "rate_limit_tier"]
        .iter()
        .find_map(|field| string_field(payload, field));
    let mut snapshot = SubscriptionQuotaSnapshot {
        plan_type,
        windows: Vec::new(),
        credits: parse_anthropic_credits(payload),
    };

    let Some(object) = payload.as_object() else {
        return snapshot;
    };

    let mut keys = object
        .keys()
        .filter(|key| *key == "five_hour" || *key == "seven_day" || key.starts_with("seven_day_"))
        .map(String::as_str)
        .collect::<Vec<_>>();
    keys.sort_by_key(|key| anthropic_window_order(key));

    for key in keys {
        let Some(window) = object.get(key) else {
            continue;
        };
        let Some(used_percent) =
            window
                .get("utilization")
                .and_then(Value::as_f64)
                .filter(|used_percent| {
                    used_percent.is_finite() && (0.0..=100.0).contains(used_percent)
                })
        else {
            continue;
        };
        let duration_mins = anthropic_window_duration(key);
        snapshot.windows.push(QuotaWindow {
            id: format!("anthropic.{key}"),
            label: anthropic_window_label(key),
            used_percent,
            window_duration_mins: Some(duration_mins),
            resets_at: window
                .get("resets_at")
                .and_then(Value::as_str)
                .and_then(format_rfc3339),
        });
    }

    snapshot
}

fn anthropic_window_order(key: &str) -> (u8, &str) {
    let order = match key {
        "five_hour" => 0,
        "seven_day" => 1,
        "seven_day_opus" => 2,
        "seven_day_sonnet" => 3,
        "seven_day_oauth_apps" => 4,
        _ => 5,
    };
    (order, key)
}

fn anthropic_window_duration(key: &str) -> i64 {
    if key == "five_hour" {
        5 * 60
    } else {
        7 * 24 * 60
    }
}

fn anthropic_window_label(key: &str) -> String {
    match key {
        "five_hour" => "5-hour".to_owned(),
        "seven_day" => "7-day".to_owned(),
        "seven_day_opus" => "7-day Opus".to_owned(),
        "seven_day_sonnet" => "7-day Sonnet".to_owned(),
        "seven_day_oauth_apps" => "7-day OAuth apps".to_owned(),
        _ => format!("7-day {}", title_case(key.trim_start_matches("seven_day_"))),
    }
}

fn title_case(value: &str) -> String {
    value
        .split(['_', '-', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn string_field(value: &Value, field: &str) -> Option<String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn format_epoch(timestamp: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|date_time| date_time.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

fn format_rfc3339(timestamp: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|date_time| {
            date_time
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::AutoSi, true)
        })
}

fn duration_label(duration_mins: i64) -> String {
    if duration_mins % (24 * 60) == 0 {
        format!("{}-day", duration_mins / (24 * 60))
    } else if duration_mins % 60 == 0 {
        format!("{}-hour", duration_mins / 60)
    } else {
        format!("{duration_mins}-minute")
    }
}

fn provider_error(message: &str) -> AppError {
    AppError::Provider(message.to_owned())
}

fn number_field(value: &Value, field: &str) -> Option<f64> {
    let raw = value.get(field)?;
    let parsed = match raw {
        Value::Number(num) => num.as_f64(),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                trimmed.parse::<f64>().ok()
            }
        }
        _ => None,
    }?;
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

fn parse_openai_credits(payload: &Value) -> Option<QuotaCredits> {
    let credits = payload.get("credits")?.as_object()?;
    let has_credits = credits
        .get("has_credits")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let unlimited = credits
        .get("unlimited")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let balance = number_field(payload.get("credits")?, "balance");
    if !has_credits && !unlimited && balance.is_none() {
        return None;
    }
    Some(QuotaCredits {
        has_credits: has_credits || balance.is_some_and(|b| b > 0.0),
        unlimited,
        balance,
        used: None,
        limit: None,
        unit: balance.map(|_| "credits".to_owned()),
    })
}

fn parse_anthropic_credits(payload: &Value) -> Option<QuotaCredits> {
    let extra = payload.get("extra_usage")?;
    if !extra
        .get("is_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let used = number_field(extra, "used_credits").map(|cents| cents / 100.0);
    let limit = number_field(extra, "monthly_limit").map(|cents| cents / 100.0);
    let balance = match (limit, used) {
        (Some(l), Some(u)) => Some((l - u).max(0.0)),
        _ => None,
    };
    Some(QuotaCredits {
        has_credits: balance.is_none_or(|b| b > 0.0),
        unlimited: limit.is_none(),
        balance,
        used,
        limit,
        unit: Some("usd".to_owned()),
    })
}

fn status_error(status: StatusCode) -> AppError {
    provider_error(&format!(
        "subscription quota request failed with status {status}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openai_credits_from_string_float_and_unlimited() {
        let string_balance = parse_openai(&json!({
            "plan_type": "plus",
            "credits": { "has_credits": true, "unlimited": false, "balance": "62500" }
        }));
        assert_eq!(
            string_balance.credits,
            Some(QuotaCredits {
                has_credits: true,
                unlimited: false,
                balance: Some(62500.0),
                used: None,
                limit: None,
                unit: Some("credits".to_owned()),
            })
        );

        let float_balance = parse_openai(&json!({
            "credits": { "has_credits": true, "unlimited": false, "balance": 12.5 }
        }));
        assert_eq!(
            float_balance.credits.as_ref().and_then(|c| c.balance),
            Some(12.5)
        );

        let unlimited = parse_openai(&json!({
            "credits": { "has_credits": false, "unlimited": true, "balance": null }
        }));
        assert!(unlimited.credits.as_ref().is_some_and(|c| c.unlimited));

        let empty = parse_openai(&json!({
            "credits": { "has_credits": false, "unlimited": false, "balance": null }
        }));
        assert!(empty.credits.is_none());
        assert!(parse_openai(&json!({})).credits.is_none());
    }

    #[test]
    fn parses_anthropic_extra_usage_in_cents() {
        let disabled = parse_anthropic(&json!({
            "extra_usage": {
                "is_enabled": false,
                "monthly_limit": 20000,
                "used_credits": 14375
            }
        }));
        assert!(disabled.credits.is_none());

        let enabled = parse_anthropic(&json!({
            "extra_usage": {
                "is_enabled": true,
                "monthly_limit": 20000,
                "used_credits": 14375
            }
        }));
        assert_eq!(
            enabled.credits,
            Some(QuotaCredits {
                has_credits: true,
                unlimited: false,
                balance: Some(56.25),
                used: Some(143.75),
                limit: Some(200.0),
                unit: Some("usd".to_owned()),
            })
        );
    }

    #[test]
    fn quota_client_initializes_and_matches_anthropic_user_agent() {
        assert!(quota_client().is_ok());
        assert_eq!(CLAUDE_CLI_USER_AGENT, "claude-cli/2.1.322");
    }
}
