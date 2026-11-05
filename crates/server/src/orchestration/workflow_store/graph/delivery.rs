use super::super::WorkflowStore;
use super::*;
use rushdino_agent::WorkflowOutcome;
use serde_json::json;
use sqlx::Row;

const WORKFLOW_LABEL_LIMIT: usize = 60;
const VERIFIER_SUMMARY_LIMIT: usize = 600;
const VERIFIER_CRITERION_LIMIT: usize = 180;
const VERIFIER_CRITERIA_LIMIT: usize = 8;
pub(super) const RESULT_LIMIT: usize = 3_000;

/// Dino's chat report for a finished or stopped Workflow, keyed by its transcript message ID.
pub(crate) enum WorkflowReport {
    Writing,
    Written(String),
    Unavailable,
}

/// A finished or stopped Workflow waiting for Dino to report it back to the user.
pub(crate) struct ReportRequest {
    pub key: String,
    pub outcome: WorkflowOutcome,
    pub objective: String,
    /// The result, or what is known about the outcome, without the link card.
    pub draft: String,
    pub user_text: Option<String>,
}

impl WorkflowStore {
    /// Persist each meaningful lifecycle event once in its source transcript.
    #[cfg(test)]
    pub(crate) async fn graph_publish(&self) -> Result<Vec<Value>, StoreError> {
        Ok(self.graph_publish_with(None).await?.0)
    }

    /// Like `graph_publish`, but with `reports` each outcome is posted only
    /// once Dino's report is written or unavailable; until then it is returned
    /// as a request. Without a report the English template is posted.
    pub(crate) async fn graph_publish_with(
        &self,
        reports: Option<&std::collections::HashMap<String, WorkflowReport>>,
    ) -> Result<(Vec<Value>, Vec<ReportRequest>), StoreError> {
        let mut requests = Vec::new();
        // A read first: the write lock is taken only when a settled state awaits delivery.
        let undelivered: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM work_events e JOIN works w ON w.work_id=e.work_id WHERE w.reason <> 'deleted' AND e.event_type='workflow_state' AND json_extract(e.payload_json,'$.state') IN ('completed','failed','cancelled','unknown','waiting_for_input') AND NOT EXISTS (SELECT 1 FROM workflow_result_messages d WHERE d.work_id=e.work_id AND d.event_cursor=e.cursor))")
            .fetch_one(&self.pool)
            .await?;
        if !undelivered {
            return Ok((Vec::new(), requests));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows=sqlx::query("SELECT e.work_id,e.cursor,e.payload_json,e.created_at AS event_created_at,w.conversation_id,g.revision_id,g.graph_json,json_extract(g.graph_json,'$.objective') AS objective FROM work_events e JOIN works w ON w.work_id=e.work_id JOIN conversations c ON c.id=w.conversation_id JOIN workflow_revisions g ON g.revision_id=json_extract(e.payload_json,'$.revisionId') WHERE w.reason <> 'deleted' AND e.event_type='workflow_state' AND json_extract(e.payload_json,'$.state') IN ('completed','failed','cancelled','unknown','waiting_for_input') AND NOT EXISTS (SELECT 1 FROM workflow_result_messages d WHERE d.work_id=e.work_id AND d.event_cursor=e.cursor) ORDER BY e.created_at,e.cursor LIMIT 100").fetch_all(&mut *tx).await?;
        let mut frames = Vec::new();
        for row in rows {
            let payload: Value = serde_json::from_str(&row.get::<String, _>("payload_json"))
                .map_err(|_| StoreError::Corrupt("workflow event"))?;
            let state = payload["state"].as_str().unwrap_or("");
            if !matches!(
                state,
                "completed" | "failed" | "cancelled" | "unknown" | "waiting_for_input"
            ) {
                continue;
            }
            let work: String = row.get("work_id");
            let cursor: i64 = row.get("cursor");
            let conversation: String = row.get("conversation_id");
            let revision: String = row.get("revision_id");
            let link = format!(
                "[{}](rushdino://workflows/{work})",
                workflow_label(row.get::<Option<String>, _>("objective").as_deref())
            );
            // This deterministic message ID is persisted and deduplicates replayed delivery.
            let message = format!("plan-result-{work}-{cursor}");
            let at = now_rfc3339_millis();
            let (outcome, plain, draft) = match state {
                "completed" => {
                    let mut content = String::new();
                    let event_created_at: String = row.get("event_created_at");
                    let graph_json: String = row.get("graph_json");
                    if let Some(result) =
                        final_result(&mut tx, &work, &revision, &graph_json, &event_created_at)
                            .await?
                    {
                        content.push_str("\n\nResult:\n\n");
                        content.push_str(&result);
                    }
                    if let Some(summary) =
                        verifier_summary(&mut tx, &work, &revision, &event_created_at).await?
                    {
                        content.push_str("\n\nReview summary: ");
                        content.push_str(&summary);
                    }
                    (
                        WorkflowOutcome::Completed,
                        format!("{link}\n\nThis workflow completed successfully.{content}"),
                        content.trim_start().to_owned(),
                    )
                }
                "failed" => {
                    let graph_json: String = row.get("graph_json");
                    let event_created_at: String = row.get("event_created_at");
                    let report = failed_verification_report(
                        &mut tx,
                        &work,
                        &revision,
                        &graph_json,
                        &event_created_at,
                    )
                    .await?;
                    let body = match report {
                        Some(report) => {
                            let mut content = format!(
                                "The final review could not confirm success. Open the workflow to review what happened.\n\nReview summary: {}",
                                report.summary
                            );
                            if !report.unmet_criteria.is_empty() {
                                content.push_str("\n\nCriteria still needing evidence:");
                                for criterion in
                                    report.unmet_criteria.iter().take(VERIFIER_CRITERIA_LIMIT)
                                {
                                    content.push_str("\n- ");
                                    content.push_str(criterion);
                                }
                                if report.unmet_criteria.len() > VERIFIER_CRITERIA_LIMIT {
                                    content.push_str(&format!(
                                        "\n- And {} more criteria.",
                                        report.unmet_criteria.len() - VERIFIER_CRITERIA_LIMIT
                                    ));
                                }
                            }
                            content
                        }
                        None => match failed_step(&mut tx, &work, &revision, &event_created_at)
                            .await?
                        {
                            Some(step) => format!(
                                "The workflow did not complete successfully: its step {step} failed. Open the workflow to review what happened."
                            ),
                            None => GENERIC_FAILURE.to_owned(),
                        },
                    };
                    (WorkflowOutcome::Failed, format!("{link}\n\n{body}"), body)
                }
                "cancelled" => {
                    let body = "This workflow was cancelled.";
                    (
                        WorkflowOutcome::Cancelled,
                        format!("{link}\n\n{body}"),
                        body.to_owned(),
                    )
                }
                "unknown" => {
                    let session_note: Option<String> = sqlx::query_scalar(
                        "SELECT error FROM workflow_attempts WHERE work_id=? AND status='unknown' AND error LIKE 'The session was not resumed%' ORDER BY completed_at DESC LIMIT 1",
                    )
                    .bind(&work)
                    .fetch_optional(&mut *tx)
                    .await?;
                    let body = session_note.unwrap_or_else(|| {
                        "The workflow outcome is uncertain. Open the workflow to review the latest state."
                            .to_owned()
                    });
                    (
                        WorkflowOutcome::Uncertain,
                        format!("{link}\n\n{body}"),
                        body.to_owned(),
                    )
                }
                "waiting_for_input" => {
                    let body = "This workflow is paused and needs attention. Open it to review what is needed.";
                    let reason = pause_reason(payload["reason"].as_str().unwrap_or(""));
                    (
                        WorkflowOutcome::Paused,
                        format!("{link}\n\n{body}"),
                        format!("{body} {reason}").trim_end().to_owned(),
                    )
                }
                _ => continue,
            };
            let content = match reports.map(|reports| reports.get(&message)) {
                None | Some(Some(WorkflowReport::Unavailable)) => plain,
                // A report reads as an ordinary chat message, without the link card.
                Some(Some(WorkflowReport::Written(report))) => report.clone(),
                Some(Some(WorkflowReport::Writing)) => continue,
                Some(None) => {
                    let user_text: Option<String> = sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user' ORDER BY created_at DESC LIMIT 1")
                        .bind(&conversation)
                        .fetch_optional(&mut *tx)
                        .await?;
                    requests.push(ReportRequest {
                        key: message,
                        outcome,
                        objective: row
                            .get::<Option<String>, _>("objective")
                            .unwrap_or_default(),
                        draft,
                        user_text,
                    });
                    continue;
                }
            };
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)").bind(&message).bind(&conversation).bind(&content).bind(&at).execute(&mut *tx).await?;
            let task_child: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_script_batches WHERE workflow_id=? UNION ALL SELECT 1 FROM task_phases WHERE workflow_id=?)")
                .bind(&work).bind(&work).fetch_one(&mut *tx).await?;
            if !task_child {
                rushdino_common::user_notifications::record_outcome(&mut tx, &message).await?;
            }
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&at)
                .bind(&conversation)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO workflow_result_messages (work_id,event_cursor,conversation_id,message_id,created_at) VALUES (?,?,?,?,?)").bind(&work).bind(cursor).bind(&conversation).bind(&message).bind(&at).execute(&mut *tx).await?;
            frames.push(json!({"type":"assistant_message","message_id":message,"run_id":message,"conversation_id":conversation,"content":content,"workflow_id":work}));
        }
        tx.commit().await?;
        Ok((frames, requests))
    }
}

struct FailedVerificationReport {
    summary: String,
    unmet_criteria: Vec<String>,
}

async fn verifier_summary(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work: &str,
    revision: &str,
    event_created_at: &str,
) -> Result<Option<String>, StoreError> {
    let output: Option<String> = sqlx::query_scalar(
        "SELECT output FROM workflow_attempts WHERE work_id=? AND revision_id=? AND node_id='__verify' AND status='succeeded' AND completed_at<=? ORDER BY ordinal DESC LIMIT 1",
    )
    .bind(work)
    .bind(revision)
    .bind(event_created_at)
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    Ok(output
        .as_deref()
        .and_then(parse_summary)
        .map(|summary| safe_bounded_text(&summary, VERIFIER_SUMMARY_LIMIT)))
}

async fn failed_verification_report(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work: &str,
    revision: &str,
    graph_json: &str,
    event_created_at: &str,
) -> Result<Option<FailedVerificationReport>, StoreError> {
    // Deliberately include failed attempts: their output carries the verifier's diagnosis.
    let attempt = sqlx::query(
        "SELECT output,input_json FROM workflow_attempts WHERE work_id=? AND revision_id=? AND node_id='__verify' AND completed_at<=? ORDER BY ordinal DESC LIMIT 1",
    )
    .bind(work)
    .bind(revision)
    .bind(event_created_at)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(attempt) = attempt else {
        return Ok(None);
    };
    let Some(output) = attempt.get::<Option<String>, _>("output") else {
        return Ok(None);
    };
    let Ok(verdict) = serde_json::from_str::<Value>(&output) else {
        return Ok(None);
    };
    let Some(summary) = verdict["summary"]
        .as_str()
        .filter(|summary| !summary.trim().is_empty())
    else {
        return Ok(None);
    };
    if !verdict["criteria"].is_array() {
        return Ok(None);
    }
    let Ok(graph) = serde_json::from_str::<Value>(graph_json) else {
        return Ok(None);
    };
    let Some(criteria) = graph["criteria"].as_array() else {
        return Ok(None);
    };
    let criteria = criteria
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let Ok(inputs) = serde_json::from_str::<Value>(attempt.get::<String, _>("input_json").as_str())
    else {
        return Ok(None);
    };
    let unmet_criteria = super::dispatch::unverified_criteria(&output, &criteria, &inputs)
        .into_iter()
        .map(|criterion| safe_bounded_text(criterion, VERIFIER_CRITERION_LIMIT))
        .filter(|criterion| !criterion.is_empty())
        .collect();
    Ok(Some(FailedVerificationReport {
        summary: safe_bounded_text(summary, VERIFIER_SUMMARY_LIMIT),
        unmet_criteria,
    }))
}

/// The step whose failure stopped the Workflow, by node ID; its error stays
/// in the Workflow audit, since it may carry provider detail.
async fn failed_step(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work: &str,
    revision: &str,
    event_created_at: &str,
) -> Result<Option<String>, StoreError> {
    let node: Option<String> = sqlx::query_scalar(
        "SELECT node_id FROM workflow_attempts WHERE work_id=? AND revision_id=? AND status='failed' AND node_id<>'__verify' AND completed_at<=? ORDER BY completed_at DESC, ordinal DESC LIMIT 1",
    )
    .bind(work)
    .bind(revision)
    .bind(event_created_at)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(node
        .map(|node| safe_bounded_text(&node, WORKFLOW_LABEL_LIMIT))
        .filter(|node| !node.is_empty()))
}

/// What the Workflow produced: the latest successful output of each node no
/// other node consumes, so the chat carries the answer and not only a link.
async fn final_result(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work: &str,
    revision: &str,
    graph_json: &str,
    event_created_at: &str,
) -> Result<Option<String>, StoreError> {
    let Ok(graph) = serde_json::from_str::<Value>(graph_json) else {
        return Ok(None);
    };
    let nodes = graph["nodes"].as_array().cloned().unwrap_or_default();
    let consumed: std::collections::HashSet<&str> = nodes
        .iter()
        .flat_map(|node| node["dependsOn"].as_array().into_iter().flatten())
        .chain(
            graph["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|edge| &edge["from"]),
        )
        .filter_map(Value::as_str)
        .collect();
    let sinks: Vec<&str> = nodes
        .iter()
        .filter_map(|node| node["id"].as_str())
        .filter(|id| !consumed.contains(id))
        .collect();
    let mut parts = Vec::new();
    for sink in &sinks {
        let output: Option<String> = sqlx::query_scalar(
            "SELECT output FROM workflow_attempts WHERE work_id=? AND revision_id=? AND node_id=? AND status='succeeded' AND completed_at<=? ORDER BY ordinal DESC LIMIT 1",
        )
        .bind(work)
        .bind(revision)
        .bind(sink)
        .bind(event_created_at)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        let Some(text) = output.as_deref().map(result_text) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        parts.push(if sinks.len() > 1 {
            format!("{}:\n{text}", safe_bounded_text(sink, WORKFLOW_LABEL_LIMIT))
        } else {
            text
        });
    }
    Ok((!parts.is_empty()).then(|| bounded_result(&parts.join("\n\n"))))
}

/// A node output as readable text: prose fields of a JSON object, or the text itself.
pub(super) fn result_text(output: &str) -> String {
    match serde_json::from_str::<Value>(output) {
        Ok(Value::Object(fields)) if fields.len() == 1 => {
            fields.values().next().map(value_text).unwrap_or_default()
        }
        Ok(Value::Object(fields)) => fields
            .iter()
            .map(|(name, value)| match value {
                Value::Array(_) => format!("{name}:\n{}", value_text(value)),
                _ => format!("{name}: {}", value_text(value)),
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        Ok(value @ (Value::String(_) | Value::Array(_))) => value_text(&value),
        _ => output.trim().to_owned(),
    }
}

/// Strings and lists of strings read as prose; anything else stays JSON.
fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

pub(super) fn bounded_result(text: &str) -> String {
    if text.chars().count() <= RESULT_LIMIT {
        return text.to_owned();
    }
    let cut: String = text.chars().take(RESULT_LIMIT).collect();
    format!(
        "{}…\n\nOpen the workflow for the full result.",
        cut.trim_end()
    )
}

fn parse_summary(output: &str) -> Option<String> {
    serde_json::from_str::<Value>(output)
        .ok()
        .and_then(|value| value["summary"].as_str().map(str::to_owned))
        .filter(|summary| !summary.trim().is_empty())
}

const GENERIC_FAILURE: &str =
    "The workflow did not complete successfully. Open the workflow to review what happened.";

/// Why a Workflow paused, for Dino's report; never a provider error.
fn pause_reason(reason: &str) -> &'static str {
    match reason {
        "paused" => "It was paused on request.",
        "budget_exhausted" => "It reached its spending budget.",
        "kill_switch" => "The safety stop paused all background work.",
        "auto_paused_failures" => "It paused itself after repeated failures.",
        _ => "",
    }
}

fn workflow_label(objective: Option<&str>) -> String {
    let flattened = objective
        .unwrap_or_default()
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '[' | ']' | '\\' | '*' | '_' | '`' | '~')
            {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let label = truncate_at_word_boundary(&flattened, WORKFLOW_LABEL_LIMIT);
    if label.is_empty() {
        "Workflow".into()
    } else {
        label
    }
}

fn safe_bounded_text(text: &str, limit: usize) -> String {
    let flattened = text
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '[' | ']' | '\\' | '*' | '_' | '`' | '~')
            {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_at_word_boundary(&flattened, limit)
}

fn truncate_at_word_boundary(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    if limit <= 1 {
        return "…".chars().take(limit).collect();
    }
    let prefix_end = text
        .char_indices()
        .nth(limit - 1)
        .map(|(index, _)| index)
        .unwrap_or(text.len());
    let prefix = &text[..prefix_end];
    let boundary = prefix.rfind(char::is_whitespace).unwrap_or(prefix.len());
    let truncated = prefix[..boundary].trim_end();
    if truncated.is_empty() {
        let fallback = text.chars().take(limit - 1).collect::<String>();
        format!("{fallback}…")
    } else {
        format!("{truncated}…")
    }
}

#[cfg(test)]
#[path = "delivery_tests.rs"]
mod tests;
