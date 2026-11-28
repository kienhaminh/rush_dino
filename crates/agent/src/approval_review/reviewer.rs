use std::{sync::Arc, time::Duration};

use chrono::Utc;
use rushdino_common::jev::{JevClient, MODEL};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::tracing::{redact::ExcerptRedactor, ModelIdentity, SpanKind, SpanStart};

use super::{
    prompts::{cli_reference, questions, rushdino_cli_parses},
    scoring::parse_signals,
    ReviewFailure, ReviewInput, ReviewOutcome, OPERATION_ID, TOOL_CALL_ID,
};

const CONTEXT_LIMIT: usize = 12_000;
const EVIDENCE_LIMIT: usize = 16_000;
const REVIEW_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Reviewer {
    pub(super) jev: Option<Arc<JevClient>>,
    pub(super) pool: SqlitePool,
    redactor: ExcerptRedactor,
    pub(super) timeout: Duration,
}

impl Reviewer {
    pub fn new(jev: Option<Arc<JevClient>>, secrets: Vec<String>, pool: SqlitePool) -> Self {
        Self {
            jev,
            pool,
            redactor: ExcerptRedactor::new(secrets, CONTEXT_LIMIT),
            timeout: REVIEW_TIMEOUT,
        }
    }

    async fn evidence(&self, input: &ReviewInput<'_>) -> Result<Value, ReviewFailure> {
        let fields = [
            input.task,
            input.command,
            input.workspace,
            input.cwd,
            input.scope,
            input.reason,
        ];
        if fields[..5].iter().any(|s| s.trim().is_empty()) {
            return Err(ReviewFailure::MissingContext);
        }
        let mut redacted = Vec::with_capacity(fields.len());
        for field in fields {
            if field.len() > CONTEXT_LIMIT {
                return Err(ReviewFailure::InputTooLarge);
            }
            let (field, truncated) = self.redactor.redact_with_limit(field, CONTEXT_LIMIT);
            if truncated {
                return Err(ReviewFailure::InputTooLarge);
            }
            if field != fields[redacted.len()] {
                return Err(ReviewFailure::RedactedContext);
            }
            redacted.push(field);
        }
        let scope =
            serde_json::from_str::<Value>(&redacted[4]).unwrap_or_else(|_| json!(redacted[4]));
        let mut context = json!({"authorized_user_request":redacted[0], "command":redacted[1], "workspace":redacted[2], "cwd":redacted[3], "scope":scope, "review_trigger":redacted[5]});
        let reference =
            crate::approval_reference::load(&self.pool, input.run_id, input.task, input.agent)
                .await
                .map_err(|_| ReviewFailure::AuditUnavailable)?;
        if let Some(reference) = reference {
            if reference["reference_only"] != true {
                return Err(ReviewFailure::MissingContext);
            }
            if reference["status"] == "unavailable" {
                return Err(if reference["reason"] == "redacted_context" {
                    ReviewFailure::RedactedContext
                } else {
                    ReviewFailure::InputTooLarge
                });
            }
            let valid = reference["status"] == "available"
                && reference["omitted_older"].is_boolean()
                && reference["messages"].as_array().is_some_and(|messages| {
                    messages.len() <= 24
                        && messages.iter().all(|message| {
                            message["id"].is_string()
                                && message["content"].is_string()
                                && message["created_at"].is_string()
                                && matches!(message["role"].as_str(), Some("user" | "assistant"))
                        })
                });
            if !valid {
                return Err(ReviewFailure::MissingContext);
            }
            let encoded = reference.to_string();
            if encoded.len() > CONTEXT_LIMIT {
                return Err(ReviewFailure::InputTooLarge);
            }
            let (safe, truncated) = self.redactor.redact_with_limit(&encoded, CONTEXT_LIMIT);
            if truncated {
                return Err(ReviewFailure::InputTooLarge);
            }
            if safe != encoded {
                return Err(ReviewFailure::RedactedContext);
            }
            if let Some(previous) = reference.get("previous_denied_action") {
                if previous["reference_only"] != true {
                    return Err(ReviewFailure::MissingContext);
                }
                if previous.to_string().len() > crate::approval_reference::MAX_ACTION_BYTES {
                    return Err(ReviewFailure::InputTooLarge);
                }
                match previous["status"].as_str() {
                    Some("available") => {
                        for field in ["review_id", "run_id", "completed_at", "command"] {
                            let text = previous[field]
                                .as_str()
                                .ok_or(ReviewFailure::MissingContext)?;
                            let limit = if field == "command" {
                                crate::approval_reference::MAX_COMMAND_BYTES
                            } else {
                                128
                            };
                            if text.trim().is_empty() {
                                return Err(ReviewFailure::MissingContext);
                            }
                            if text.len() > limit {
                                return Err(ReviewFailure::InputTooLarge);
                            }
                        }
                        context["previous_action_comparison"] = json!({"reference_only":true,"same_command_text":previous["command"].as_str()==Some(input.command)});
                    }
                    Some("unavailable")
                        if previous["reason"]
                            .as_str()
                            .is_some_and(|reason| !reason.is_empty() && reason.len() <= 128)
                            && previous.get("command").is_none() => {}
                    _ => return Err(ReviewFailure::MissingContext),
                }
            }
            context["conversation_reference"] = reference;
        }
        if input
            .command
            .split_whitespace()
            .any(|word| word == "rushdino" || word.ends_with("/rushdino"))
        {
            context["host_cli_reference"] = cli_reference();
        }
        if !crate::tracing::redact::json_strings_unchanged(&context, &|text| {
            let (safe, truncated) = self.redactor.redact_with_limit(text, CONTEXT_LIMIT);
            !truncated && safe == text
        }) {
            return Err(ReviewFailure::RedactedContext);
        }
        if context.to_string().len() > EVIDENCE_LIMIT {
            return Err(ReviewFailure::InputTooLarge);
        }
        Ok(context)
    }

    pub async fn review(&self, input: &ReviewInput<'_>) -> ReviewOutcome {
        let id = Uuid::new_v4().to_string();
        let evidence = self.evidence(input).await;
        let action_digest = evidence.as_ref().ok().map(|value| {
            format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(value).expect("evidence serializes"))
            )
        });
        let captured = match &evidence {
            Ok(value) => value.clone(),
            Err(failure) => json!({"omitted":failure.code()}),
        };
        let parent = crate::tracing::scope::current();
        let call_id = TOOL_CALL_ID.try_with(Clone::clone).ok();
        let operation_id = OPERATION_ID.try_with(Clone::clone).ok();
        let started = sqlx::query("INSERT INTO shell_reviews (id,run_id,agent_id,tool_call_id,operation_id,trace_id,parent_span_id,provider,requested_model,action_digest,evidence_json,status,created_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,'pending',?)")
            .bind(&id).bind(input.run_id).bind(input.agent).bind(&call_id).bind(&operation_id)
            .bind(parent.as_ref().map(|p| &p.trace_id)).bind(parent.as_ref().map(|p| &p.span_id))
            .bind("typesafe")
            .bind(MODEL).bind(action_digest).bind(captured.to_string()).bind(Utc::now().to_rfc3339())
            .execute(&self.pool).await;
        if let Err(error) = started {
            tracing::error!(%error, "could not persist automatic review request");
            return ReviewOutcome::Failed(ReviewFailure::AuditUnavailable);
        }
        let span = parent.map(|parent| {
            parent.child_with_identity(
                ModelIdentity {
                    provider: "typesafe".into(),
                    model: MODEL.into(),
                    auth_method: "api_key".into(),
                },
                SpanStart {
                    attributes: Some(
                        json!({"review_id":id,"tool_call_id":call_id,"requested_model":MODEL}),
                    ),
                    ..SpanStart::new(SpanKind::Control, "security.review")
                },
            )
        });
        let result = match evidence {
            Ok(context) => self.assess(context).await,
            Err(failure) => ReviewOutcome::Failed(failure),
        };
        let (status, assessment, failure) = match &result {
            ReviewOutcome::Completed(assessment) => (
                "completed",
                Some(serde_json::to_string(assessment).expect("assessment serializes")),
                None,
            ),
            ReviewOutcome::Failed(failure) => ("failed", None, Some(failure.code())),
        };
        let saved = sqlx::query("UPDATE shell_reviews SET status=?,assessment_json=?,failure=?,completed_at=? WHERE id=? AND status='pending'")
            .bind(status).bind(assessment).bind(failure).bind(Utc::now().to_rfc3339()).bind(&id).execute(&self.pool).await;
        let result = match saved {
            Ok(saved) if saved.rows_affected() == 1 => result,
            _ => {
                tracing::error!(review_id=%id, "could not persist automatic review result");
                ReviewOutcome::Failed(ReviewFailure::AuditUnavailable)
            }
        };
        if let Some(span) = span {
            match &result {
                ReviewOutcome::Completed(assessment) => {
                    span.set_attribute("assessment", json!(assessment));
                    span.finish_ok(Some(&assessment.rationale));
                }
                ReviewOutcome::Failed(failure) => {
                    span.set_attribute("review_failure", json!(failure.code()));
                    span.finish_error(Some(failure.code()));
                }
            }
        }
        result
    }

    async fn assess(&self, evidence: Value) -> ReviewOutcome {
        let Some(jev) = &self.jev else {
            return ReviewOutcome::Failed(ReviewFailure::MissingCredential);
        };
        let response = match tokio::time::timeout(
            self.timeout,
            jev.evaluate_response(evidence.clone(), &questions()),
        )
        .await
        {
            Err(_) => return ReviewOutcome::Failed(ReviewFailure::Timeout),
            Ok(Err(_)) => return ReviewOutcome::Failed(ReviewFailure::Provider),
            Ok(Ok(response)) => response,
        };
        match parse_signals(response) {
            Ok(signals) => ReviewOutcome::Completed(Box::new(signals.assessment(
                rushdino_cli_parses(evidence["command"].as_str().unwrap_or_default()),
            ))),
            Err(()) => ReviewOutcome::Failed(ReviewFailure::InvalidResponse),
        }
    }
}
