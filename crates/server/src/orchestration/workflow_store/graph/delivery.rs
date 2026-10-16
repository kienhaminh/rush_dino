use super::super::WorkflowStore;
use super::*;
use serde_json::json;
use sqlx::Row;

const WORKFLOW_LABEL_LIMIT: usize = 60;
const VERIFIER_SUMMARY_LIMIT: usize = 600;
const VERIFIER_CRITERION_LIMIT: usize = 180;
const VERIFIER_CRITERIA_LIMIT: usize = 8;

impl WorkflowStore {
    /// Persist each meaningful lifecycle event once in its source transcript.
    pub(crate) async fn graph_publish(&self) -> Result<Vec<Value>, StoreError> {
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
            let content = match state {
                "completed" => {
                    let mut content = format!("{link}\n\nThis workflow completed successfully.");
                    let event_created_at: String = row.get("event_created_at");
                    if let Some(summary) =
                        verifier_summary(&mut tx, &work, &revision, &event_created_at).await?
                    {
                        content.push_str("\n\nReview summary: ");
                        content.push_str(&summary);
                    }
                    content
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
                    match report {
                        Some(report) => {
                            let mut content = format!(
                                "{link}\n\nThe final review could not confirm success. Open the workflow to review what happened.\n\nReview summary: {}",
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
                        None => generic_failure_report(&link),
                    }
                }
                "cancelled" => format!("{link}\n\nThis workflow was cancelled."),
                "unknown" => format!(
                    "{link}\n\nThe workflow outcome is uncertain. Open the workflow to review the latest state."
                ),
                "waiting_for_input" => format!(
                    "{link}\n\nThis workflow is paused and needs attention. Open it to review what is needed."
                ),
                _ => continue,
            };
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)").bind(&message).bind(&conversation).bind(&content).bind(&at).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&at)
                .bind(&conversation)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO workflow_result_messages (work_id,event_cursor,conversation_id,message_id,created_at) VALUES (?,?,?,?,?)").bind(&work).bind(cursor).bind(&conversation).bind(&message).bind(&at).execute(&mut *tx).await?;
            frames.push(json!({"type":"assistant_message","message_id":message,"run_id":message,"conversation_id":conversation,"content":content,"workflow_id":work}));
        }
        tx.commit().await?;
        Ok(frames)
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

fn parse_summary(output: &str) -> Option<String> {
    serde_json::from_str::<Value>(output)
        .ok()
        .and_then(|value| value["summary"].as_str().map(str::to_owned))
        .filter(|summary| !summary.trim().is_empty())
}

fn generic_failure_report(link: &str) -> String {
    format!(
        "{link}\n\nThe workflow did not complete successfully. Open the workflow to review what happened."
    )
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
