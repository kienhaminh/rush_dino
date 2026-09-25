//! Task-scoped readiness is derived from fresh observed evidence, never installation alone.
use super::{connection_context as context, OrchestrationService, PilotApiError};
use axum::http::StatusCode;
use rushdino_common::{orchestration::ProbeTask, PilotConnectionProfile};
use serde_json::{json, Value};
pub(super) const CLASSES: [&str; 6] = [
    "metadata",
    "protocol",
    "auth",
    "inference",
    "tool",
    "lifecycle",
];
pub(super) fn error(code: &'static str) -> PilotApiError {
    PilotApiError::new(
        StatusCode::CONFLICT,
        code,
        "Inspect connection readiness and the retained command before retrying.",
    )
}
impl OrchestrationService {
    pub(super) fn connection(&self, id: &str) -> Result<&PilotConnectionProfile, PilotApiError> {
        self.pilot
            .as_ref()
            .and_then(|p| p.connection_profiles.iter().find(|p| p.id() == id))
            .ok_or_else(|| {
                PilotApiError::new(
                    StatusCode::NOT_FOUND,
                    "connection_not_found",
                    "Connection not found.",
                )
            })
    }
    pub(super) async fn connection_report(
        &self,
        owner: &str,
        work: Option<&str>,
        task: ProbeTask,
    ) -> Result<Value, PilotApiError> {
        let snapshot = if let Some(id) = work {
            Some(self.store.get_work(owner, id).await?.ok_or_else(|| {
                PilotApiError::new(StatusCode::NOT_FOUND, "work_not_found", "Work not found.")
            })?)
        } else {
            None
        };
        let mut items = Vec::new();
        let unresolved = self.store.unresolved_invocations().await?;
        if let Some(pilot) = &self.pilot {
            for profile in &pilot.connection_profiles {
                let ctx = match context::inspect(profile).await {
                    Ok(context) => context,
                    Err(_) => {
                        let blocked = unresolved || !self.execution_enabled;
                        let mut reasons = Vec::new();
                        if !self.execution_enabled {
                            reasons.push(
                                json!({"state":"blocked","code":"pilot_activation_required"}),
                            );
                        }
                        if unresolved {
                            reasons.push(json!({"state":"blocked","code":"invocation_unresolved"}));
                        }
                        reasons.push(
                            json!({"state":"unknown","code":"connection_context_unavailable"}),
                        );
                        items.push(json!({"connectionId":profile.id(),"task":task,
                            "contextFingerprint":null,"liveQualified":false,
                            "readiness":if blocked {"blocked"} else {"unknown"},
                            "reasons":reasons,
                            "evidence":[],"qualifiedEvidenceIds":[]}));
                        continue;
                    }
                };
                let setup = if work.is_none() {
                    self.store.setup_work(owner, profile.id()).await?
                } else {
                    None
                };
                let setup_snapshot = if let Some(id) = &setup {
                    self.store.get_work(owner, id).await?
                } else {
                    None
                };
                let mut item = context::descriptor(profile, &ctx);
                let mut reasons: Vec<(&str, &str)> = Vec::new();
                if !ctx.installed {
                    reasons.push(("missing", "installation_missing"));
                }
                if !ctx.supported {
                    reasons.push(("unsupported", "adapter_unqualified"));
                }
                if !self.execution_enabled {
                    reasons.push(("blocked", "pilot_activation_required"));
                }
                if unresolved {
                    reasons.push(("blocked", "invocation_unresolved"));
                }
                let policy_error = snapshot
                    .as_ref()
                    .and_then(|s| self.probe_policy(s, profile.id(), None).err());
                if let Some(PilotApiError::Setup { body, .. }) = &policy_error {
                    reasons.push((
                        "blocked",
                        body["error"]
                            .as_str()
                            .unwrap_or("connection_policy_blocked"),
                    ));
                }
                if let Some(s) = snapshot.as_ref().or(setup_snapshot.as_ref()) {
                    if s["state"] == "unknown"
                        || s["state"] == "cancelling"
                        || s["state"] == "failed"
                        || s["state"] == "cancelled"
                        || s["state"] == "completed"
                    {
                        reasons.push(("blocked", "work_not_eligible"));
                    }
                    if s["deadline"].as_str().is_some_and(|d| {
                        d <= chrono::Utc::now()
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                            .as_str()
                    }) {
                        reasons.push(("blocked", "deadline_expired"));
                    }
                    let b = &s["budget"];
                    if !b["limits"]["max_cost_usd"].is_null() && b["costUnknown"] == true {
                        reasons.push(("blocked", "cost_usage_unknown"));
                    }

                    if b["attemptsConsumed"].as_u64().unwrap_or(0)
                        >= b["limits"]["max_attempts"].as_u64().unwrap_or(0)
                    {
                        reasons.push(("blocked", "attempt_limit_reached"));
                    }
                    if b["tokensUsedKnown"]
                        .as_u64()
                        .unwrap_or(0)
                        .saturating_add(b["tokensReserved"].as_u64().unwrap_or(0))
                        >= b["limits"]["max_tokens"].as_u64().unwrap_or(0)
                    {
                        reasons.push(("blocked", "token_limit_reached"));
                    }
                }
                let evidence = if let Some(subject) = work.or(setup.as_deref()) {
                    self.store
                        .connection_evidence(owner, profile.id(), Some(subject))
                        .await?
                } else {
                    Vec::new()
                };
                let mut qualified = Vec::new();
                let mut dimensions = Vec::new();
                let mut effective = Value::Null;
                for class in CLASSES {
                    let latest = evidence
                        .iter()
                        .find(|e| e["class"] == class && e["task"] == task.as_str());
                    let mut observed = false;
                    if let Some(e) = latest {
                        let fresh = e["contextFingerprint"] == ctx.fingerprint
                            && e["expiresAt"].as_str().is_some_and(|t| {
                                t > chrono::Utc::now()
                                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                                    .as_str()
                            });
                        if !fresh {
                            reasons.push(("unknown", "evidence_stale"));
                        } else if e["state"] != "completed" {
                            reasons.push(("unknown", "probe_not_completed"));
                        } else {
                            let r = &e["result"];
                            let reply = &r["reply"];
                            match reply["outcome"].as_str() {
                                Some("supported") => {
                                    let caps = reply["capabilities"].as_array();
                                    let has =
                                        |v: &str| caps.is_some_and(|c| c.iter().any(|x| x == v));
                                    let qualified_class = match class {
                                        "tool" => {
                                            has("scope")
                                                && has(match task {
                                                    ProbeTask::Planner => "planning",
                                                    ProbeTask::Code => "code_write",
                                                    ProbeTask::Test => "test",
                                                    ProbeTask::Review => "review",
                                                })
                                        }
                                        "lifecycle" => has("lifecycle"),
                                        "inference" => {
                                            e["requestedModel"].is_null()
                                                || reply["effectiveModel"] == e["requestedModel"]
                                        }
                                        _ => true,
                                    };
                                    if qualified_class && r["code"] == "probe_supported" {
                                        observed = true;
                                        qualified.push(e["invocationId"].clone());
                                        if class == "inference" {
                                            effective = reply["effectiveModel"].clone();
                                        }
                                    } else {
                                        reasons
                                            .push(("blocked", "required_capability_not_observed"));
                                    }
                                }
                                Some("auth_required") => {
                                    reasons.push(("auth_required", "authentication_required"))
                                }
                                Some("refuted") | Some("blocked") => {
                                    reasons.push(("blocked", "probe_denied"))
                                }
                                _ => reasons.push(("unknown", "probe_inconclusive")),
                            }
                        }
                    } else {
                        reasons.push(("unknown", "evidence_missing"));
                    }
                    dimensions.push(json!({"class":class,"observed":observed,"declared":false}));
                }
                let order = [
                    "missing",
                    "unsupported",
                    "auth_required",
                    "blocked",
                    "unknown",
                    "ready",
                ];
                let state = order
                    .iter()
                    .find(|s| reasons.iter().any(|(state, _)| state == *s))
                    .copied()
                    .unwrap_or("ready");
                reasons.sort_by_key(|(state, code)| {
                    (order.iter().position(|s| s == state).unwrap_or(5), *code)
                });
                reasons.dedup();
                item["task"] = json!(task);
                item["readiness"] = json!(state);
                item["reasons"] = json!(reasons
                    .iter()
                    .map(|(s, c)| json!({"state":s,"code":c}))
                    .collect::<Vec<_>>());
                item["dimensions"] = json!(dimensions);
                item["effectiveModel"] = effective;
                item["evidence"] = json!(evidence);
                item["qualifiedEvidenceIds"] = json!(qualified);
                if let Some(snapshot) = setup_snapshot {
                    item["setupWork"] = json!({"workId":snapshot["workId"],"workVersion":snapshot["workVersion"],"deadline":snapshot["deadline"],"budget":snapshot["budget"],"state":snapshot["state"],"reason":snapshot["reason"]});
                }
                items.push(item);
            }
        }
        // Configured workspace order is the stable routing preference.
        if let Some(s) = snapshot {
            if let Some(order) =
                s["policySnapshot"]["workspace"]["connection_profile_ids"].as_array()
            {
                items.sort_by_key(|i| {
                    order
                        .iter()
                        .position(|x| x == &i["connectionId"])
                        .unwrap_or(usize::MAX)
                });
            }
        }
        Ok(json!({"schemaVersion":1,"items":items}))
    }
    pub(super) fn probe_policy(
        &self,
        snapshot: &Value,
        connection: &str,
        class: Option<&str>,
    ) -> Result<(), PilotApiError> {
        let policy = &snapshot["policySnapshot"];
        if !policy["connections"]
            .as_array()
            .is_some_and(|v| v.iter().any(|p| p["id"] == connection))
        {
            return Err(error("connection_decision_required"));
        }
        if policy["purpose"] == "connection_setup" {
            return Ok(());
        }
        let pilot = self
            .pilot
            .as_ref()
            .ok_or_else(|| error("pilot_activation_required"))?;
        let workspace = pilot
            .workspaces
            .iter()
            .find(|w| Some(w.id.as_str()) == snapshot["workspaceProfileId"].as_str())
            .ok_or_else(|| error("workspace_policy_revoked"))?;
        if serde_json::to_value(workspace).ok().as_ref() != Some(&policy["workspace"]) {
            return Err(error("workspace_policy_changed"));
        }
        if !workspace
            .connection_profile_ids
            .iter()
            .any(|id| id == connection)
        {
            return Err(error("connection_policy_revoked"));
        }
        let scope = pilot
            .scopes
            .iter()
            .find(|s| s.id == workspace.scope_id)
            .ok_or_else(|| error("scope_policy_revoked"))?;
        if serde_json::to_value(scope).ok().as_ref() != Some(&policy["scope"]) {
            return Err(error("scope_policy_changed"));
        }
        if let Some(class) = class {
            if !scope
                .allowed_operations
                .iter()
                .any(|o| o == &format!("probe_{class}"))
            {
                return Err(error("probe_scope_denied"));
            }
        }
        Ok(())
    }
}
