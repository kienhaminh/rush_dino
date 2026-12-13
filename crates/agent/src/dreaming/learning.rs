//! Automatic evaluation of internal skill revisions. Only recorded, bounded trials
//! can authorize an install. Every decision stays attached to the original snapshot.
use std::path::Path;

use super::{
    behavior, calibration, idle_gate, impact, routing::DreamRoutes, runs, sim, telemetry, versions,
    Dreamer,
};
use crate::agent_manager::MAIN_BOT_ID;
use chrono::{Duration, Utc};
use rushdino_common::{config::DreamingConfig, digest::sha256_hex, AppError, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

pub(super) async fn event(
    conn: &mut SqliteConnection,
    id: &str,
    dream: &str,
    status: &str,
    reason: &str,
    data: &Value,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_proposal_events(proposal_id,dream_id,status,reason,created_at,data_json)
        VALUES(?1,?2,?3,?4,?5,?6)",
    )
    .bind(id)
    .bind(dream)
    .bind(status)
    .bind(reason)
    .bind(Utc::now().to_rfc3339())
    .bind(data.to_string())
    .execute(conn)
    .await?;
    Ok(())
}

pub(super) async fn pending(pool: &SqlitePool) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dream_skill_review_queue)")
            .fetch_one(pool)
            .await?,
    )
}

async fn sources(conn: &mut SqliteConnection, id: &str) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar("WITH support AS (SELECT * FROM dream_skill_support WHERE proposal_id=?1)
        SELECT o.content FROM observations o JOIN (SELECT DISTINCT observation_id FROM support) s ON s.observation_id=o.id
        WHERE (SELECT count(DISTINCT task_id) FROM support)>=2
        AND (SELECT count(DISTINCT observation_id) FROM support)=(SELECT json_array_length(evidence_json) FROM dream_skill_proposals WHERE id=?1)
        ORDER BY o.id").bind(id).fetch_all(conn).await?)
}

fn fingerprint(sources: &[String]) -> String {
    sha256_hex(json!(sources).to_string().as_bytes())
}

/// Called twice under the journal writer lock, including on crash recovery.
pub(super) async fn eligible(conn: &mut SqliteConnection, id: &str) -> Result<bool> {
    let row=sqlx::query("SELECT * FROM dream_skill_review_queue q
        WHERE q.id=?1 AND q.status='verified' AND julianday(q.created_at)>julianday('now','-1 day')
        AND (SELECT status FROM dream_calibration_checks WHERE route_key=json_extract(q.data_json,'$.route')
            ORDER BY id DESC LIMIT 1)='passed'
        AND NOT EXISTS (SELECT 1 FROM runtime_runs WHERE state NOT IN ('completed','failed','aborted'))
        AND NOT EXISTS (SELECT 1 FROM agent_messages WHERE state IN ('pending','processing'))")
        .bind(id).fetch_optional(&mut *conn).await?;
    let Some(row) = row else { return Ok(false) };
    let data: Value = serde_json::from_str(row.get("data_json")).unwrap_or_default();
    let evidence = sources(conn, id).await?;
    let suite_ok = data["cases"].as_array().is_some_and(|cases| {
        cases.len() == 3
            && ["missing_context", "changed_file", "current_context"]
                .iter()
                .all(|expected| {
                    cases.iter().any(|c| {
                        c["id"] == *expected
                            && c["candidate"]["status"] == "pass"
                            && matches!(c["baseline"]["status"].as_str(), Some("fail" | "pass"))
                    })
                })
            && cases.iter().any(|c| c["baseline"]["status"] == "fail")
    });
    Ok(evidence.len() >= 2
        && data["suite"] == "document-freshness-v1"
        && suite_ok
        && data["scores"]["faithful"]
            .as_f64()
            .is_some_and(|score| score >= 0.8)
        && data["scores"]["portable"]
            .as_f64()
            .is_some_and(|score| score >= 0.8)
        && behavior::relevant(row.get("before_text"), row.get("candidate"), &evidence)
        && data["verdict"] == "pass"
        && data["sourceHash"] == fingerprint(&evidence)
        && data["candidateHash"] == sha256_hex(row.get::<&str, _>("candidate").as_bytes())
        && data["baseHash"] == row.get::<&str, _>("base_hash")
        && data["baseHash"] == sha256_hex(row.get::<&str, _>("before_text").as_bytes()))
}

#[derive(sqlx::FromRow)]
struct Revision {
    id: String,
    skill: String,
    base_hash: String,
    candidate: String,
    diff: String,
    before_text: String,
    status: String,
    data_json: String,
    created_at: String,
}

struct Reviewer<'a> {
    engine: &'a Dreamer,
    dream: &'a str,
    routes: &'a DreamRoutes<'a>,
    settings: &'a DreamingConfig,
}

impl Reviewer<'_> {
    async fn record(
        &self,
        item: &Revision,
        status: &str,
        reason: &str,
        data: &Value,
    ) -> Result<()> {
        let mut tx = self.engine.pool.begin_with("BEGIN IMMEDIATE").await?;
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM dream_skill_proposals WHERE id=?1 AND status='proposed')",
        )
        .bind(&item.id)
        .fetch_one(&mut *tx)
        .await?;
        if active {
            // Release the single outstanding slot for a rejected or stale revision.
            let exhausted=status=="inconclusive" && sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM dream_proposal_events WHERE proposal_id=?1 AND status='inconclusive'")
                .bind(&item.id).fetch_one(&mut *tx).await?>=2;
            if matches!(status, "rejected" | "stale" | "unsupported") || exhausted {
                sqlx::query(
                    "UPDATE dream_skill_proposals SET status='dismissed',decided_at=?2 WHERE id=?1",
                )
                .bind(&item.id)
                .bind(Utc::now().to_rfc3339())
                .execute(&mut *tx)
                .await?;
            }
            event(&mut tx, &item.id, self.dream, status, reason, data).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn examine(&self, item: &Revision) -> Result<()> {
        let pool = self.engine.pool.as_ref();
        let budget = self.settings.token_budget;
        let empty = json!({});
        if !self
            .engine
            .skills
            .snapshot(&item.skill)
            .is_ok_and(|s| s.hash == item.base_hash)
        {
            return self
                .record(
                    item,
                    "stale",
                    "The skill is disabled, unavailable or changed",
                    &empty,
                )
                .await;
        }
        let evidence = sources(&mut *pool.acquire().await?, &item.id).await?;
        if evidence.len() < 2 {
            return self.record(
                item, "unverified",
                "Two independent tasks with current source access and exact skill exposure are required",
                &empty,
            ).await;
        }
        if !behavior::relevant(&item.before_text, &item.candidate, &evidence) {
            return self
                .record(
                    item,
                    "unsupported",
                    "No isolated behavioral suite covers the entire change",
                    &empty,
                )
                .await;
        }
        let scope = format!("skill:{}", item.skill);
        if sim::recent_failed_diff(pool, &scope, &scope, &item.diff).await? {
            return self
                .record(
                    item,
                    "rejected",
                    "This exact edit was rejected or reverted before",
                    &empty,
                )
                .await;
        }
        let route = self.routes.get(MAIN_BOT_ID)?;
        let route_key = json!([
            route.choice.provider_name,
            route.choice.profile_id,
            route.choice.model
        ])
        .to_string();
        let prior: Value = serde_json::from_str(&item.data_json).unwrap_or_default();
        let fresh = chrono::DateTime::parse_from_rfc3339(&item.created_at)
            .is_ok_and(|t| Utc::now() - t.with_timezone(&Utc) < Duration::days(1));
        if item.status != "verified"
            || !fresh
            || prior["route"] != route_key
            || prior["sourceHash"] != fingerprint(&evidence)
        {
            let check =
                calibration::check(pool, &route_key, &route.judge, self.dream, budget).await?;
            if !check.admission_allowed || check.status != "passed" {
                return self
                    .record(
                        item,
                        "inconclusive",
                        "Judge calibration has not passed",
                        &json!({"route":route_key,"calibration":check.status}),
                    )
                    .await;
            }
            let added = similar::TextDiff::from_lines(&item.before_text, &item.candidate)
                .iter_all_changes()
                .filter(|c| c.tag() == similar::ChangeTag::Insert)
                .map(|c| c.value().to_owned())
                .collect::<String>();
            if added.trim().is_empty() {
                return self
                    .record(
                        item,
                        "unsupported",
                        "A deletion alone cannot establish a replacement procedure",
                        &empty,
                    )
                    .await;
            }
            let faith = route.judge.faithful_chance(&added, &evidence).await?;
            let portable = route.judge.team_lesson_chance(&added, &evidence).await?;
            let scores = json!({"faithful":faith,"portable":portable,"route":route_key});
            if !(faith >= 0.8 && portable >= 0.8) {
                return self
                    .record(
                        item,
                        "rejected",
                        "Insufficient support for a shared procedure",
                        &scores,
                    )
                    .await;
            }
            let mut trial = behavior::evaluate(
                pool,
                self.routes,
                self.dream,
                budget,
                &item.skill,
                &item.before_text,
                &item.candidate,
                &evidence,
            )
            .await?;
            trial["scores"] = scores;
            trial["route"] = route_key.clone().into();
            trial["sourceHash"] = fingerprint(&evidence).into();
            trial["baseHash"] = item.base_hash.clone().into();
            trial["candidateHash"] = sha256_hex(item.candidate.as_bytes()).into();
            let status = match trial["verdict"].as_str() {
                Some("pass") => "verified",
                Some("reject") => "rejected",
                Some("unsupported") => "unsupported",
                _ => "inconclusive",
            };
            let reason = trial["reason"].as_str().unwrap_or("Trial incomplete");
            self.record(item, status, reason, &trial).await?;
            if status != "verified" {
                return Ok(());
            }
        }
        let cooldown = Duration::minutes(i64::from(self.settings.idle_commit_cooldown_minutes));
        for bot in std::iter::once(self.engine.bots.get_main()).chain(self.engine.bots.list()) {
            if !idle_gate::bot_ready_for_silent_commit(pool, &bot.name, cooldown, Utc::now())
                .await?
            {
                return Ok(());
            }
        }
        if self.engine.skills.is_disabled(&item.skill) {
            return Ok(());
        }
        versions::activate_automatic(pool, &self.engine.home, &item.id).await
    }
}

pub(super) async fn review(
    engine: &Dreamer,
    routes: &DreamRoutes<'_>,
    dream: &str,
    settings: &DreamingConfig,
) -> Result<()> {
    let pool = engine.pool.as_ref();
    let reviewer = Reviewer {
        engine,
        dream,
        routes,
        settings,
    };
    let rows = sqlx::query_as::<_, Revision>(
        "SELECT * FROM dream_skill_review_queue ORDER BY created_at,id LIMIT ?1",
    )
    .bind(settings.max_operations as i64)
    .fetch_all(pool)
    .await?;
    for item in rows {
        if runs::spent(pool, dream).await? >= settings.token_budget {
            break;
        }
        if let Err(error) =
            telemetry::with_proposal(&item.id, Box::pin(reviewer.examine(&item))).await
        {
            tracing::warn!(%error,proposal=item.id,"skill review deferred");
            if !matches!(error, AppError::Conflict(_)) {
                reviewer
                    .record(
                        &item,
                        "inconclusive",
                        "Validation unavailable, retry with a later dream",
                        &json!({}),
                    )
                    .await?;
            }
        }
    }
    Ok(())
}

pub(super) async fn monitor(pool: &SqlitePool, home: &Path, dream: &str) -> Result<()> {
    let active:Vec<(String,String,String)>=sqlx::query_as("SELECT proposal_id,skill,after_hash FROM dream_skill_versions v WHERE v.state='active' AND v.automatic=1
        AND NOT EXISTS(SELECT 1 FROM dream_skill_versions newer WHERE newer.skill=v.skill AND newer.created_at>v.created_at AND newer.state='active')")
        .fetch_all(pool).await?;
    for (id, skill, hash) in active {
        if !versions::read_image(home, &skill).is_ok_and(|b| sha256_hex(&b) == hash) {
            continue;
        }
        let (before, after, old_ids, new_ids) = impact::skill_samples(pool, &id).await?;

        let fail = after.signal_rate.unwrap_or_default() - before.signal_rate.unwrap_or_default();
        let corrections =
            after.correction_rate.unwrap_or_default() - before.correction_rate.unwrap_or_default();
        let supported = after.tasks >= 5 && before.feedback_tasks >= 5 && after.feedback_tasks >= 5;
        let cheaper = before
            .cost_usd
            .zip(after.cost_usd)
            .is_some_and(|(b, a)| b > 0.0 && a / b <= 0.9 + 1e-12);
        // Differences of exact sample proportions can round just below a boundary.
        let (status, reason) = if supported && fail.max(corrections) + f64::EPSILON >= 0.3 {
            (
                "regressed",
                "Failure or correction rate rose by at least 30 percentage points",
            )
        } else if supported
            && fail <= 0.0
            && corrections <= 0.0
            && (-fail.min(corrections) + f64::EPSILON >= 0.2 || cheaper)
        {
            (
                "confirmed",
                "Matched outcomes improved without higher failure or correction rates",
            )
        } else {
            ("measuring", "Collecting comparable outcomes")
        };
        let savings = before
            .cost_usd
            .zip(after.cost_usd)
            .filter(|_| status == "confirmed")
            .map(|(b, a)| (b - a) * after.tasks as f64);
        let data = json!({"before":before,"after":after,"beforeTaskIds":old_ids,"afterTaskIds":new_ids,
            "observedTasks":after.tasks,"savingsUsd":savings});
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let previous:(String,String)=sqlx::query_as("SELECT status,data_json FROM dream_proposal_events WHERE proposal_id=?1 ORDER BY id DESC LIMIT 1")
            .bind(&id).fetch_one(&mut *tx).await?;
        if after.tasks == 0 && previous.0 == "applied" {
            tx.commit().await?;
            continue;
        }
        if previous.0 != status
            || serde_json::from_str::<Value>(&previous.1).ok().as_ref() != Some(&data)
        {
            event(&mut tx, &id, dream, status, reason, &data).await?;
        }
        tx.commit().await?;
        if status == "regressed" {
            if let Err(error) = versions::rollback(pool, home, &id).await {
                tracing::warn!(%error, proposal=id,"automatic rollback deferred");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "learning_tests.rs"]
mod tests;
