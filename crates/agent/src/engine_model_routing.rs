//! Select only at lane activation; persist the applied plan before preparing model input.
use rushdino_common::{models::Role, AppError, Result};
use serde_json::json;

use crate::model_routing::{Decision, ModelEffort, Selection, DEADLINE};

impl crate::engine::AgentEngine {
    pub(crate) async fn select_run_model(
        &self,
        run_id: &str,
        conversation_id: &str,
        request: &str,
        selection: &Selection,
    ) -> Result<ModelEffort> {
        let saved: Option<String> =
            sqlx::query_scalar("SELECT decision_json FROM run_model_selections WHERE run_id=?")
                .bind(run_id)
                .fetch_one(self.pool.as_ref())
                .await?;
        if let Some(saved) = saved {
            return applied(&saved);
        }
        let start = std::time::Instant::now();
        let work = async {
            if request.len() > 8192 {
                return Ok::<Decision, AppError>(selection.fallback("request_too_large"));
            }
            if !self.runtime.get_selected_skills(run_id).await?.is_empty() {
                return Ok(selection.fallback("selected_skills"));
            }
            let messages = self
                .conversation
                .context_snapshot(conversation_id, None)
                .await?;
            // Media and opaque tool outputs are not silently represented as plain text.
            if messages.iter().any(|m| {
                m.rich_content.as_ref().is_some_and(|rich| {
                    rich.blocks.iter().any(|b| {
                        matches!(
                            b,
                            rushdino_common::rich_content::RichContentBlock::Image { .. }
                        )
                    })
                })
            }) {
                return Ok(selection.fallback("media_context"));
            }
            let steering: Vec<String> =
                sqlx::query_scalar("SELECT message_id FROM run_steering WHERE run_id=?")
                    .bind(run_id)
                    .fetch_all(self.pool.as_ref())
                    .await?;
            let relevant: Vec<_> = messages
                .iter()
                .rev()
                .filter(|m| {
                    matches!(m.role, Role::User | Role::Assistant) && !steering.contains(&m.id)
                })
                .take(6)
                .collect();
            // Check complete strings before slicing, so truncation cannot expose part of a secret.
            if relevant.iter().any(|m| {
                self.tracer
                    .redact_with_limit(&m.content, m.content.len().saturating_mul(2))
                    .0
                    != m.content
            }) {
                return Ok(selection.fallback("sensitive_context"));
            }
            let mut context: Vec<_> = relevant.into_iter()
                .map(|m| json!({"role":m.role,"text":&m.content[..m.content.floor_char_boundary(600)],"truncated":m.content.len()>600}))
                .collect();
            context.reverse();
            let state =
                json!({"request":request,"recent_context":context,"context_is_excerpt":true});
            let safe = crate::tracing::redact::json_strings_unchanged(&state, &|text| {
                let (safe, cut) = self.tracer.redact_with_limit(text, 16384);
                !cut && safe == text
            });
            if !safe {
                return Ok(selection.fallback("sensitive_context"));
            }
            Ok(selection.decide(self.routing_jev.as_deref(), state).await)
        };
        let stopped = async {
            loop {
                let run = self.runtime.get_run(run_id).await?;
                if run.abort_requested || run.state != crate::runtime::RunState::Running {
                    return Err(AppError::Agent(
                        "run cancelled before model selection".into(),
                    ));
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        };
        let mut decision: Decision = tokio::select! {
            biased;
            result = stopped => result?,
            result = tokio::time::timeout(DEADLINE, work) => match result {
                Ok(result) => result?,
                Err(_) => selection.fallback("timeout"),
            },
        };
        decision.duration_ms = start.elapsed().as_millis() as u64;
        if let Some(evidence) = &decision.evidence {
            if evidence.to_string().len() > 16384
                || !crate::tracing::redact::json_strings_unchanged(evidence, &|text| {
                    let (safe, cut) = self.tracer.redact_with_limit(text, 16384);
                    !cut && safe == text
                })
            {
                decision.evidence = None;
            }
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Reset deletes the run; abort marks it. Neither may publish a late selection.
        let live: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=? AND state='running' AND abort_requested=0)")
            .bind(run_id).fetch_one(&mut *tx).await?;
        if !live {
            return Err(AppError::Agent(
                "run cancelled before model selection committed".into(),
            ));
        }
        let saved: Option<String> =
            sqlx::query_scalar("SELECT decision_json FROM run_model_selections WHERE run_id=?")
                .bind(run_id)
                .fetch_one(&mut *tx)
                .await?;
        let plan = if let Some(saved) = saved {
            applied(&saved)?
        } else {
            sqlx::query("UPDATE run_model_selections SET decision_json=? WHERE run_id=?")
                .bind(json!(decision).to_string())
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE runtime_runs SET model=?, updated_at=? WHERE id=?")
                .bind(&decision.applied.model)
                .bind(chrono::Utc::now().to_rfc3339())
                .bind(run_id)
                .execute(&mut *tx)
                .await?;
            decision.applied
        };
        tx.commit().await?;
        Ok(plan)
    }
}

fn applied(saved: &str) -> Result<ModelEffort> {
    serde_json::from_str::<Decision>(saved)
        .map(|d| d.applied)
        .map_err(|_| AppError::Agent("invalid saved model selection".into()))
}
