use std::time::Duration;

use serde_json::json;

use rushdino_agent::{
    jev::JevClient, ApprovalMetadata, InputRequest, InputRequestResult, InputRequestStatus,
};
use rushdino_common::Result;

use crate::{input_request_gate::InputRequestGate, state::AppState};

const MAX_DETERMINISTIC_CHARS: usize = 80;
const JEV_APPROVAL_TIMEOUT: Duration = Duration::from_millis(2_500);
const JEV_ALLOW_MIN: f64 = 0.80;
const JEV_DENY_MIN: f64 = 0.80;
const JEV_OPPOSITE_MAX: f64 = 0.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalVerdict {
    Allow,
    AllowOnce,
    Deny,
    NotAReply,
}

impl ApprovalVerdict {
    fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::AllowOnce => "allow_once",
            Self::Deny => "deny",
            Self::NotAReply => "not_a_reply",
        }
    }

    fn selected_value(self, approval: &ApprovalMetadata) -> Option<&str> {
        match self {
            Self::Allow => Some(approval.allow_value.as_str()),
            Self::AllowOnce => Some(
                approval
                    .allow_once_value
                    .as_deref()
                    .unwrap_or(approval.allow_value.as_str()),
            ),
            Self::Deny => Some(approval.deny_value.as_str()),
            Self::NotAReply => None,
        }
    }
}

pub(crate) fn strip_enclosing_punctuation(mut text: &str) -> &str {
    loop {
        let trimmed = text
            .trim()
            .trim_end_matches(['.', '!', ',', ';', ':'])
            .trim();
        let unwrapped = trimmed
            .strip_prefix("<<")
            .and_then(|s| s.strip_suffix(">>"))
            .or_else(|| trimmed.strip_prefix('«').and_then(|s| s.strip_suffix('»')))
            .or_else(|| trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
            .or_else(|| {
                trimmed
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
            })
            .or_else(|| trimmed.strip_prefix('“').and_then(|s| s.strip_suffix('”')))
            .or_else(|| trimmed.strip_prefix('‘').and_then(|s| s.strip_suffix('’')));
        match unwrapped {
            Some(inner) => text = inner,
            None => return trimmed,
        }
    }
}

fn strip_optional_bot_prefix(normalized: &str, bot_name: Option<&str>) -> String {
    let Some(bot) = bot_name
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
    else {
        return normalized.to_owned();
    };
    let with_at = format!("@{bot}");
    for prefix in [with_at.as_str(), bot.as_str()] {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            let clean = rest
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '-'))
                .trim();
            if !clean.is_empty() {
                return clean.to_owned();
            }
        }
    }
    normalized.to_owned()
}

fn has_negation_word(normalized: &str) -> bool {
    const NEGATIONS: &[&str] = &[
        "không",
        "khong",
        "đừng",
        "dung",
        "chưa",
        "chua",
        "no",
        "don't",
        "dont",
        "not",
        "never",
        "cancel",
        "deny",
        "denied",
        "decline",
        "reject",
        "stop",
        "hủy",
        "huỷ",
        "từ chối",
    ];
    if normalized.contains("từ chối") || normalized.contains("don't") {
        return true;
    }
    normalized
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .any(|tok| NEGATIONS.contains(&tok))
}

fn matches_allow_once(normalized: &str) -> bool {
    matches!(
        normalized,
        "cho chạy 1 lần"
            | "chỉ lần này"
            | "một lần thôi"
            | "1 lần"
            | "chạy 1 lần"
            | "chạy một lần"
            | "allow once"
            | "this once"
            | "just once"
            | "once"
    )
}

fn matches_allow(normalized: &str) -> bool {
    matches!(
        normalized,
        "đồng ý"
            | "đồng ý cho chạy"
            | "cho chạy"
            | "cho chạy đi"
            | "cho phép"
            | "duyệt"
            | "cấp quyền"
            | "đồng ý cấp quyền"
            | "ok"
            | "ok cho chạy"
            | "ok chạy đi"
            | "ok cho phép"
            | "chạy đi"
            | "được"
            | "được nhé"
            | "cứ chạy đi"
            | "allow"
            | "approve"
            | "approved"
            | "yes"
            | "yes allow"
            | "yes run it"
            | "go ahead"
            | "run it"
            | "okay"
            | "sure"
            | "proceed"
            | "permit"
    )
}

fn matches_deny(normalized: &str) -> bool {
    matches!(
        normalized,
        "không"
            | "không đồng ý"
            | "không cho"
            | "không cho chạy"
            | "không cho phép"
            | "từ chối"
            | "hủy"
            | "huỷ"
            | "dừng"
            | "dừng lại"
            | "thôi"
            | "đừng chạy"
            | "đừng"
            | "no"
            | "deny"
            | "denied"
            | "decline"
            | "reject"
            | "don't allow"
            | "dont allow"
            | "do not allow"
            | "cancel"
            | "stop"
            | "nope"
    )
}

pub(crate) fn classify_deterministic(
    text: &str,
    supports_once: bool,
    bot_name: Option<&str>,
) -> ApprovalVerdict {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_DETERMINISTIC_CHARS
        || trimmed.contains('?')
    {
        return ApprovalVerdict::NotAReply;
    }
    let lowered = strip_enclosing_punctuation(trimmed).to_lowercase();
    let candidate = strip_optional_bot_prefix(&lowered, bot_name);
    let collapsed = candidate
        .replace(',', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return ApprovalVerdict::NotAReply;
    }
    if matches_deny(&collapsed) {
        return ApprovalVerdict::Deny;
    }
    if has_negation_word(&collapsed) {
        return ApprovalVerdict::NotAReply;
    }
    if supports_once && matches_allow_once(&collapsed) {
        return ApprovalVerdict::AllowOnce;
    }
    if matches_allow(&collapsed) {
        return ApprovalVerdict::Allow;
    }
    ApprovalVerdict::NotAReply
}

pub(crate) fn pick_target_approval<'a>(
    pending: &'a [InputRequest],
    text: &str,
) -> Option<&'a InputRequest> {
    let approvals: Vec<&InputRequest> = pending
        .iter()
        .filter(|req| req.approval.is_some())
        .collect();
    match approvals.as_slice() {
        [] => None,
        [only] => Some(*only),
        many => {
            let lowered = text.to_lowercase();
            let mut matched = many.iter().copied().filter(|req| {
                req.approval
                    .as_ref()
                    .map(|a| a.bot_name.trim().to_lowercase())
                    .filter(|name| !name.is_empty())
                    .is_some_and(|name| lowered.contains(&name))
            });
            let first = matched.next()?;
            if matched.next().is_some() {
                None
            } else {
                Some(first)
            }
        }
    }
}

async fn evaluate_target(
    target: &InputRequest,
    text: &str,
    jev: Option<&JevClient>,
) -> Option<(InputRequest, ApprovalVerdict)> {
    let approval = target.approval.as_ref()?;
    let supports_once = approval.allow_once_value.is_some();
    let det = classify_deterministic(text, supports_once, Some(&approval.bot_name));
    if det != ApprovalVerdict::NotAReply {
        return Some((target.clone(), det));
    }

    let jev = jev?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let state = json!({
        "operator_message": trimmed,
        "approval_request": {
            "bot_name": approval.bot_name,
            "summary": approval.summary,
            "reason": approval.reason,
        },
    });
    let scores = match tokio::time::timeout(JEV_APPROVAL_TIMEOUT, jev.judge_approval_reply(state))
        .await
    {
        Ok(Ok(scores)) => scores,
        Ok(Err(error)) => {
            tracing::warn!(%error, "jev approval reply judge failed; leaving message as normal chat");
            return None;
        }
        Err(_) => {
            tracing::warn!("jev approval reply judge timed out; leaving message as normal chat");
            return None;
        }
    };
    let verdict = if !trimmed.contains('?')
        && scores.grants_permission >= JEV_ALLOW_MIN
        && scores.denies_permission < JEV_OPPOSITE_MAX
    {
        ApprovalVerdict::Allow
    } else if scores.denies_permission >= JEV_DENY_MIN
        && scores.grants_permission < JEV_OPPOSITE_MAX
    {
        ApprovalVerdict::Deny
    } else {
        ApprovalVerdict::NotAReply
    };
    (verdict != ApprovalVerdict::NotAReply).then(|| (target.clone(), verdict))
}

async fn resolve_with_gate(
    gate: &InputRequestGate,
    conversation_id: &str,
    text: &str,
    jev: Option<&JevClient>,
) -> Result<Option<(InputRequest, ApprovalVerdict)>> {
    let pending = gate.list_pending_for_conversation(conversation_id);
    let Some(target) = pick_target_approval(&pending, text).cloned() else {
        return Ok(None);
    };
    let Some((req, verdict)) = evaluate_target(&target, text, jev).await else {
        return Ok(None);
    };
    let Some(approval) = req.approval.as_ref() else {
        return Ok(None);
    };
    let Some(value) = verdict.selected_value(approval) else {
        return Ok(None);
    };
    let values = json!({ approval.field_name.clone(): value });
    let resolved = gate.resolve(&req.request_id, InputRequestResult::submitted(values))?;
    Ok(Some((resolved, verdict)))
}

/// Inspects an operator Desktop message on `conversation_id` and, when there is a pending
/// system approval request whose target and intent unambiguously match, resolves it server-side.
pub(crate) async fn try_resolve_conversation_approval(
    state: &AppState,
    conversation_id: &str,
    text: &str,
) -> Result<Option<(InputRequest, ApprovalVerdict)>> {
    let jev = state.engine_opt().and_then(|engine| engine.jev());
    let Some((resolved, verdict)) =
        resolve_with_gate(&state.input_gate, conversation_id, text, jev.as_deref()).await?
    else {
        return Ok(None);
    };
    let _ = state
        .runtime_logs
        .insert(
            "info",
            "input_request",
            "approval resolved via chat reply",
            Some(json!({
                "requestId": resolved.request_id,
                "runId": resolved.run_id,
                "conversationId": resolved.conversation_id,
                "status": InputRequestStatus::Submitted,
                "verdict": verdict.as_str(),
                "via": "chat_reply",
            })),
        )
        .await;
    Ok(Some((resolved, verdict)))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{routing::post, Json, Router};
    use rushdino_agent::{
        ApprovalKind, ApprovalMetadata, InputFieldOption, InputFieldSpec, InputFieldType,
        InputRequestKind, InputRequestPayload, InputRequestSpec,
    };

    use super::*;

    fn sample_approval(bot_name: &str, allow_once: bool) -> ApprovalMetadata {
        ApprovalMetadata {
            kind: if allow_once {
                ApprovalKind::Browser
            } else {
                ApprovalKind::SandboxWiden
            },
            bot_name: bot_name.to_owned(),
            summary: "Write 2 paths outside the sandbox".to_owned(),
            reason: Some("Update assigned files".to_owned()),
            paths: vec!["crates/desktop/src/state.rs".to_owned()],
            hosts: Vec::new(),
            command: Some("python3 script.py".to_owned()),
            warning: None,
            scope_note: None,
            field_name: "answer".to_owned(),
            allow_value: "allow".to_owned(),
            allow_label: "Allow".to_owned(),
            allow_once_value: allow_once.then(|| "once".to_owned()),
            allow_once_label: allow_once.then(|| "Allow once".to_owned()),
            deny_value: "deny".to_owned(),
            deny_label: "Deny".to_owned(),
        }
    }

    fn sample_request(id: &str, bot_name: &str, allow_once: bool) -> InputRequest {
        let approval = sample_approval(bot_name, allow_once);
        InputRequest {
            computer: None,
            request_id: id.to_owned(),
            agent_id: Some(format!("bot-{bot_name}")),
            session_id: "desktop".to_owned(),
            conversation_id: "desktop".to_owned(),
            run_id: Some("run-1".to_owned()),
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    version: 1,
                    columns: 1,
                    kind: InputRequestKind::Question,
                    title: format!("Allow {bot_name}?"),
                    description: Some("Approve action".to_owned()),
                    submit_label: None,
                    cancel_label: None,
                    fields: vec![InputFieldSpec {
                        name: "answer".to_owned(),
                        label: "Answer".to_owned(),
                        description: None,
                        field_type: InputFieldType::Select,
                        required: true,
                        placeholder: None,
                        default_value: None,
                        min: None,
                        max: None,
                        min_length: None,
                        max_length: None,
                        options: vec![
                            InputFieldOption {
                                label: "Allow".to_owned(),
                                value: "allow".to_owned(),
                                ..Default::default()
                            },
                            InputFieldOption {
                                label: "Deny".to_owned(),
                                value: "deny".to_owned(),
                                ..Default::default()
                            },
                        ],
                        section: None,
                        visible_when: None,
                    }],
                    sections: Vec::new(),
                },
            },
            approval: Some(approval),
            paused: None,
            created_at: chrono::Utc::now().to_rfc3339(),
        }
    }

    #[test]
    fn deterministic_classifier_handles_vn_en_guillemets_and_guards() {
        assert_eq!(
            classify_deterministic("đồng ý cho chạy", false, Some("Ethan")),
            ApprovalVerdict::Allow
        );
        assert_eq!(
            classify_deterministic("<<đồng ý cho chạy>>", false, Some("Ethan")),
            ApprovalVerdict::Allow
        );
        assert_eq!(
            classify_deterministic("Ethan, ok cho chạy!", false, Some("Ethan")),
            ApprovalVerdict::Allow
        );
        assert_eq!(
            classify_deterministic("Yes, allow!", false, Some("Ethan")),
            ApprovalVerdict::Allow
        );
        assert_eq!(
            classify_deterministic("cho chạy 1 lần", true, Some("Ethan")),
            ApprovalVerdict::AllowOnce
        );
        assert_eq!(
            classify_deterministic("không cho chạy", false, Some("Ethan")),
            ApprovalVerdict::Deny
        );
        assert_eq!(
            classify_deterministic("don't allow", false, Some("Ethan")),
            ApprovalVerdict::Deny
        );
        // Guards: questions, negations, and long chat never auto-approve.
        assert_eq!(
            classify_deterministic("đồng ý cho chạy?", false, Some("Ethan")),
            ApprovalVerdict::NotAReply
        );
        assert_eq!(
            classify_deterministic("chưa cho chạy được đâu", false, Some("Ethan")),
            ApprovalVerdict::NotAReply
        );
        assert_eq!(
            classify_deterministic("không được đâu", false, Some("Ethan")),
            ApprovalVerdict::NotAReply
        );
    }

    #[test]
    fn multi_request_disambiguates_only_when_exact_bot_named() {
        let req_a = sample_request("r1", "Ethan", false);
        let req_b = sample_request("r2", "Mica", false);
        let list = [req_a, req_b];
        assert!(pick_target_approval(&list, "đồng ý cho chạy").is_none());
        assert_eq!(
            pick_target_approval(&list, "Ethan đồng ý cho chạy").map(|r| r.request_id.as_str()),
            Some("r1")
        );
        assert!(pick_target_approval(&list, "Ethan và Mica đều ok").is_none());
    }

    #[tokio::test]
    async fn resolve_with_gate_supports_deterministic_and_jev_fail_closed() {
        let gate = InputRequestGate::for_tests();
        let req = sample_request("r1", "Ethan", false);
        let waiter = tokio::spawn({
            let gate = gate.clone();
            let req = req.clone();
            async move { gate.request_input(req).await }
        });
        while !gate.has_pending("r1") {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }

        let mode: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("question"));
        let app = Router::new().route(
            "/jev",
            post({
                let mode = Arc::clone(&mode);
                move |Json(_): Json<serde_json::Value>| {
                    let mode = Arc::clone(&mode);
                    async move {
                        match *mode.lock().unwrap() {
                            "allow" => Json(json!({
                                "model": "jev-latest",
                                "answers": {
                                    "grants_permission": { "type": "noul", "noul": 0.92 },
                                    "denies_permission": { "type": "noul", "noul": 0.05 }
                                }
                            })),
                            "question" => Json(json!({
                                "model": "jev-latest",
                                "answers": {
                                    "grants_permission": { "type": "noul", "noul": 0.40 },
                                    "denies_permission": { "type": "noul", "noul": 0.10 }
                                }
                            })),
                            _ => Json(json!({ "invalid": true })),
                        }
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let jev = JevClient::with_endpoint("test-key", format!("http://{addr}/jev")).unwrap();

        // Ambiguous question leaves gate open even if Jev were confused (question mark fails closed).
        let none = resolve_with_gate(&gate, "desktop", "Sao phải sửa file này?", Some(&jev))
            .await
            .unwrap();
        assert!(none.is_none());
        assert!(gate.has_pending("r1"));

        // Malformed Jev fails closed.
        *mode.lock().unwrap() = "malformed";
        let none = resolve_with_gate(&gate, "desktop", "ừ làm đi em", Some(&jev))
            .await
            .unwrap();
        assert!(none.is_none());
        assert!(gate.has_pending("r1"));

        // High-confidence Jev approval resolves the pending gate.
        *mode.lock().unwrap() = "allow";
        let resolved = resolve_with_gate(&gate, "desktop", "ừ anh duyệt nhé", Some(&jev))
            .await
            .unwrap()
            .expect("expected Jev resolution");
        assert_eq!(resolved.1, ApprovalVerdict::Allow);
        let result = waiter.await.unwrap().unwrap();
        assert_eq!(
            result,
            InputRequestResult::submitted(json!({"answer": "allow"}))
        );

        server.abort();
    }
}
