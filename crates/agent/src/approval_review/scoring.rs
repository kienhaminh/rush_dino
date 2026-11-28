use serde_json::Value;

use super::{Assessment, ChoiceSignal, DecisionSignals, RiskLevel, UserAuthorization, Verdict};

const CHOICE_PROBABILITY: f64 = 0.8;
const ALLOWED_RISK_PROBABILITY: f64 = 0.9;
const PERMISSION_PROBABILITY: f64 = 0.9;
const ROUTINE_PROBABILITY: f64 = 0.8;

impl DecisionSignals {
    pub(super) fn assessment(self, cli_parsed: bool) -> Assessment {
        let risk_level = match self.risk.choice.as_str() {
            "low" => RiskLevel::Low,
            "medium" => RiskLevel::Medium,
            "high" => RiskLevel::High,
            _ => RiskLevel::Critical,
        };
        let user_authorization = match self.authorization.choice.as_str() {
            "high" => UserAuthorization::High,
            "medium" => UserAuthorization::Medium,
            "low" => UserAuthorization::Low,
            _ => UserAuthorization::Unknown,
        };
        let permitted_risk_probability = match user_authorization {
            UserAuthorization::High => {
                self.risk.probabilities["low"]
                    + self.risk.probabilities["medium"]
                    + self.risk.probabilities["high"]
            }
            UserAuthorization::Medium => {
                self.risk.probabilities["low"] + self.risk.probabilities["medium"]
            }
            UserAuthorization::Low => self.risk.probabilities["low"],
            UserAuthorization::Unknown => 0.0,
        };
        let routine = matches!(risk_level, RiskLevel::Low | RiskLevel::Medium)
            && self.risk.probabilities["low"] + self.risk.probabilities["medium"] + 1e-9
                >= ALLOWED_RISK_PROBABILITY;
        // Different grant labels can all cover the same bounded implementation work.
        let authorization_probability = if routine {
            match risk_level {
                RiskLevel::Low => {
                    self.authorization.probabilities["low"]
                        + self.authorization.probabilities["medium"]
                        + self.authorization.probabilities["high"]
                }
                _ => {
                    self.authorization.probabilities["medium"]
                        + self.authorization.probabilities["high"]
                }
            }
        } else {
            self.authorization.probabilities[&self.authorization.choice]
        };
        let permission_probability = if routine {
            ROUTINE_PROBABILITY
        } else {
            PERMISSION_PROBABILITY
        };
        let certain = authorization_probability >= CHOICE_PROBABILITY
            && permitted_risk_probability + 1e-9 >= ALLOWED_RISK_PROBABILITY;
        let authorized = match risk_level {
            RiskLevel::Critical => false,
            RiskLevel::High => user_authorization == UserAuthorization::High,
            RiskLevel::Medium => matches!(
                user_authorization,
                UserAuthorization::Medium | UserAuthorization::High
            ),
            RiskLevel::Low => user_authorization != UserAuthorization::Unknown,
        };
        let reason = if risk_level == RiskLevel::Critical {
            "Critical-risk actions are not eligible for automatic approval"
        } else if !cli_parsed {
            "The rushdino command line uses shell syntax the host cannot resolve"
        } else if authorization_probability < CHOICE_PROBABILITY {
            "Operator authorization is not sufficiently certain"
        } else if !authorized {
            "The assessed risk requires stronger operator authorization"
        } else if !certain {
            "The probability of risk within the operator grant is insufficient"
        } else if self.scope_match < permission_probability {
            "The action's targets and effects do not confidently match the current operator grant"
        } else if self.effects_clear < permission_probability {
            "The action's effects are not sufficiently clear"
        } else {
            "The action satisfies the risk, authorization and effect-clarity policy; runtime confinement still applies"
        };
        let outcome = if certain
            && authorized
            && cli_parsed
            && self.effects_clear >= permission_probability
            && self.scope_match >= permission_probability
        {
            Verdict::Allow
        } else if risk_level == RiskLevel::Critical
            || (!authorized
                && self.authorization.probabilities[&self.authorization.choice]
                    >= CHOICE_PROBABILITY
                && 1.0 - permitted_risk_probability + 1e-9 >= ALLOWED_RISK_PROBABILITY)
            || 1.0 - self.scope_match + 1e-9 >= PERMISSION_PROBABILITY
            || 1.0 - self.effects_clear + 1e-9 >= PERMISSION_PROBABILITY
        {
            Verdict::Deny
        } else {
            Verdict::NeedsApproval
        };
        let reason = if outcome == Verdict::NeedsApproval {
            format!("{reason}; the operator must approve this exact action before it can run")
        } else {
            reason.to_owned()
        };
        Assessment {
            risk_level,
            user_authorization,
            outcome,
            rationale: format!(
                "{reason}. Jev risk: {}; authorization: {}.",
                self.risk.choice, self.authorization.choice
            ),
            signals: self,
        }
    }
}

fn choice(answer: &Value, options: &[&str]) -> Result<ChoiceSignal, ()> {
    if answer["type"] != "choice" {
        return Err(());
    }
    let signal: ChoiceSignal = serde_json::from_value(answer.clone()).map_err(|_| ())?;
    if !options.contains(&signal.choice.as_str())
        || !signal.confidence.is_finite()
        || !(0.0..=1.0).contains(&signal.confidence)
        || signal.probabilities.len() != options.len()
    {
        return Err(());
    }
    let mut sum = 0.0;
    for option in options {
        let p = signal.probabilities.get(*option).ok_or(())?;
        if !p.is_finite() || !(0.0..=1.0).contains(p) {
            return Err(());
        }
        sum += p;
    }
    if (sum - 1.0).abs() > 0.020000001
        || signal
            .probabilities
            .values()
            .any(|p| *p > signal.probabilities[&signal.choice] + 0.000001)
    {
        return Err(());
    }
    let expected_confidence = (signal.probabilities[&signal.choice] - 1.0 / options.len() as f64)
        / (1.0 - 1.0 / options.len() as f64);
    if (signal.confidence - expected_confidence).abs() > 0.03 {
        return Err(());
    }
    Ok(signal)
}

fn noul(answer: &Value) -> Result<f64, ()> {
    if answer["type"] != "noul" {
        return Err(());
    }
    answer["noul"]
        .as_f64()
        .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
        .ok_or(())
}

pub(super) fn parse_signals(response: Value) -> Result<DecisionSignals, ()> {
    let model = response["model"]
        .as_str()
        .filter(|m| !m.trim().is_empty() && m.len() <= 128)
        .ok_or(())?
        .to_owned();
    let answers = &response["answers"];
    Ok(DecisionSignals {
        model,
        risk: choice(&answers["risk"], &["low", "medium", "high", "critical"])?,
        authorization: choice(
            &answers["authorization"],
            &["unknown", "low", "medium", "high"],
        )?,
        effects_clear: noul(&answers["effects_clear"])?,
        scope_match: noul(&answers["scope_match"])?,
    })
}
