use std::collections::HashSet;

use chrono::Utc;
use rushdino_common::Result;
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_agent::observations::Observation;

use crate::{
    checks::{self, Relation},
    comprehend::{Candidate, Comprehended},
    idle_gate,
    records::{self, DerivedRecord},
};

use super::{
    guards::{
        cited, claim_of, claim_of_record, contents, held_in, issue_of, kind_of, near_miss_of,
        supported_record, supports_guidance, text_of, with_near_miss,
    },
    Checked, Consolidator, Labels, Plan, Proposed, Stop,
};

impl Consolidator<'_> {
    pub(super) async fn add(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let mut evidence = cited(&proposed.evidence, labels)?;
        evidence.sort_by_key(|observation| observation.sequence);
        let kind = kind_of(proposed)?;
        let claim = self.registered(claim_of(proposed, None)?).await?;
        let text = text_of(proposed, &kind)?;
        let target = if kind == "guidance" {
            supports_guidance(&evidence)?;
            Some(
                proposed
                    .target
                    .clone()
                    .filter(|target| !target.trim().is_empty())
                    .ok_or_else(|| Stop::Drop("Guidance names no target".to_owned()))?,
            )
        } else {
            None
        };
        if kind == "guidance" {
            if self.calibration_tripped {
                return Err(Stop::Drop(
                    "calibration circuit breaker active; Guidance admission paused".to_owned(),
                ));
            }
            if !checks::guidance_target_supported(target.as_deref()) {
                return Err(Stop::Drop(format!(
                    "Guidance target {} is not supported for delivery in this scope",
                    target.as_deref().unwrap_or("<missing>")
                )));
            }
            if let Some(bot_id) = checks::guidance_agent_id(target.as_deref()) {
                let exists: i64 =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE id = ?1)")
                        .bind(bot_id)
                        .fetch_one(&**self.pool)
                        .await
                        .map_err(rushdino_common::AppError::from)?;
                if exists == 0 {
                    return Err(Stop::Drop(format!("Guidance names unknown bot {bot_id}")));
                }
            }
        }
        let mut team_ready = true;
        if target.as_deref() == Some("team") {
            if claim.scope != "global" {
                return Err(Stop::Drop(
                    "team Guidance requires global claim scope".to_owned(),
                ));
            }
            team_ready = self.team_evidence(&evidence).await?;
        }
        let near_miss = if target.as_deref() == Some("team") {
            None
        } else {
            near_miss_of(proposed, labels)?
        };
        let ids: Vec<String> = evidence
            .iter()
            .map(|observation| observation.id.clone())
            .collect();
        let memory_scope = self
            .effective_memory_scope(&kind, target.as_deref(), &evidence)
            .await?;
        let mut collisions = Vec::new();
        for record in known.iter_mut().filter(|record| {
            record.kind == kind
                && record.memory_scope == memory_scope
                && (kind != "guidance"
                    || record
                        .target
                        .as_deref()
                        .unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG)
                        == target
                            .as_deref()
                            .unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG))
        }) {
            // A record saved before its attribute's alias was registered keeps the alias.
            let recorded = self.registered(claim_of_record(record)).await?;
            match checks::relation(&claim, &recorded) {
                Relation::Same => {
                    let new: Vec<String> = ids
                        .iter()
                        .filter(|id| !record.evidence.contains(id))
                        .cloned()
                        .collect();
                    if new.is_empty() {
                        return Ok(());
                    }
                    record.evidence.extend(new.iter().cloned());
                    let mut change = self.change("attach", "applied");
                    change.record_id = Some(record.id.clone());
                    change.base_version = Some(record.version);
                    change.evidence = new.clone();
                    match plan
                        .records
                        .iter_mut()
                        .find(|planned| planned.id == record.id)
                    {
                        Some(planned) => planned.evidence.extend(new),
                        None => plan.attached.push((record.id.clone(), new)),
                    }
                    plan.changes.push(change);
                    plan.operations += 1;
                    if record.status == "waiting" {
                        self.test_waiting(record, near_miss, plan).await?;
                    }
                    return Ok(());
                }
                Relation::NearCollision(parts) => collisions.push((record.id.clone(), parts)),
                Relation::Different => {}
            }
        }
        self.unblocked(&claim, &ids).await?;
        let issue = (kind == "guidance").then(|| issue_of(proposed, &claim));
        if let Some(issue) = &issue {
            self.one_new_per_issue(issue, target.as_deref(), plan)
                .await?;
            let target_scope = target
                .as_deref()
                .unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG);
            let edit_diff = format!("add: {text}");
            if crate::sim::recent_failed_diff(self.pool, issue, target_scope, &edit_diff).await? {
                return Err(Stop::Drop(format!(
                    "SIM recorded this exact failed diff for \"{issue}\""
                )));
            }
            let route = self
                .routes
                .get(self.scope_bot)
                .map_err(|error| Stop::Defer(error.to_string()))?;
            let key = json!([
                route.choice.provider_name,
                route.choice.profile_id,
                route.choice.model
            ])
            .to_string();
            let calibration = crate::calibration::check(
                self.pool,
                &key,
                &route.judge,
                self.dream_id,
                self.token_budget,
            )
            .await?;
            if !calibration.admission_allowed {
                return Err(Stop::Defer(format!(
                    "judge calibration {}: Guidance admission paused",
                    calibration.status
                )));
            }
            if let Some(retired) = records::retired_of_issue(self.pool, issue, target_scope).await?
            {
                if team_ready && !self.misread_now(&retired.id).await? {
                    return self.return_retired(retired, issue, ids, plan).await;
                }
            }
        }
        let written_from = if kind == "guidance" {
            held_in(&evidence)
        } else {
            &evidence[..]
        };
        if target.as_deref() != Some("team") {
            self.faithful(&text, &contents(written_from)).await?;
        }
        let id = Uuid::new_v4().to_string();
        let qualifiers = checks::qualifiers_at_add(&text, &proposed.qualifiers);
        let (status, text, detail, cases) = if kind == "guidance" && !team_ready {
            ("waiting", text, json!({}), vec![])
        } else if kind == "guidance" {
            let candidate = Candidate {
                excluded_ids: std::slice::from_ref(&id),
                target: target.as_deref(),
                text: text.clone(),
                qualifiers: &qualifiers,
                evidence: &ids,
                sources: if target.as_deref() == Some("team") {
                    self.team_sources(&ids).await?
                } else {
                    contents(written_from)
                },
                near_miss: near_miss.clone(),
            };
            match self.comprehend(candidate, plan).await? {
                Comprehended::Waiting => ("waiting", text, json!({}), vec![]),
                Comprehended::Passed {
                    text,
                    detail,
                    cases,
                } => ("proposed", text, detail, cases),
            }
        } else {
            ("proposed", text, json!({}), vec![])
        };
        let now = Utc::now().to_rfc3339();
        let record = DerivedRecord {
            id,
            kind,
            subject: claim.subject.trim().to_owned(),
            attribute: claim.attribute.trim().to_owned(),
            claim_scope: claim.scope.clone(),
            memory_scope,
            polarity: claim.polarity.clone(),
            conditions: claim.conditions.trim().to_owned(),
            issue,
            target,
            tier: "short_term".to_owned(),
            qualifiers,
            text: text.clone(),
            evidence: ids.clone(),
            status: status.to_owned(),
            version: 0,
            created_at: now.clone(),
            updated_at: now,
        };
        let mut change = self.change("add", status);
        change.record_id = Some(record.id.clone());
        change.base_version = Some(0);
        change.evidence = ids;
        change.detail = with_near_miss(detail, near_miss.as_deref());
        if record.target.as_deref() == Some("team") && record.status == "waiting" {
            change.detail["teamCandidate"] = json!(true);
        }
        change.text = Some(text);
        for (episode, applies, bot, model) in cases {
            plan.cases.push((
                record.id.clone(),
                change.id.clone(),
                episode,
                applies,
                bot,
                model,
            ));
        }
        plan.changes.push(change);
        for (other, parts) in collisions {
            let mut logged = self.change("near_collision", "logged");
            logged.record_id = Some(record.id.clone());
            logged.inputs = vec![other];
            logged.reason = Some(format!(
                "same subject and attribute; {} differ",
                parts.join(", ")
            ));
            logged.detail = json!({"differs": parts});
            plan.changes.push(logged);
        }
        known.push(record.clone());
        plan.records.push(record);
        plan.operations += 1;
        Ok(())
    }

    pub(super) async fn effective_memory_scope(
        &self,
        kind: &str,
        target: Option<&str>,
        evidence: &[&Observation],
    ) -> Result<String> {
        let mut memory_scope = if target == Some("team") {
            rushdino_agent::memory_scope::GENERAL.to_owned()
        } else {
            infer_memory_scope(self.pool, kind, target, evidence).await?
        };
        if kind == "memory"
            && memory_scope == rushdino_agent::memory_scope::GENERAL
            && self.scope_bot != self.routes.main_id()
        {
            memory_scope = rushdino_agent::memory_scope::bot_scope(self.scope_bot);
        }
        Ok(memory_scope)
    }

    /// Team rules need attributable, shareable support; the proposed target is not evidence.
    pub(super) async fn team_evidence(&self, evidence: &[&Observation]) -> Checked<bool> {
        for observation in evidence {
            match team_source(self.pool, observation).await? {
                TeamSource::Bot(_) | TeamSource::Operational => {}
                TeamSource::Space => {
                    return Err(Stop::Drop(
                        "Space evidence cannot support team Guidance".to_owned(),
                    ))
                }
                TeamSource::Unknown => {
                    return Err(Stop::Drop(
                        "unattributed evidence cannot support team Guidance".to_owned(),
                    ))
                }
            }
        }
        Ok(!evidence.is_empty())
    }

    /// Tests waiting Guidance `record` now that it has another episode; it is proposed when it
    /// passes and dropped when it keeps failing, while the evidence stays attached.
    pub(super) async fn test_waiting(
        &self,
        record: &mut DerivedRecord,
        near_miss: Option<String>,
        plan: &mut Plan,
    ) -> Checked<()> {
        supported_record(record)?;
        if record.target.as_deref() == Some("team") {
            let observations = self.observations(&record.evidence).await?;
            if !self
                .team_evidence(&observations.iter().collect::<Vec<_>>())
                .await?
            {
                return Ok(());
            }
        }
        // The add may wait in this batch's plan; commit writes it before settling it.
        let planned = plan
            .changes
            .iter()
            .find(|change| {
                change.operation == "add" && change.record_id.as_deref() == Some(&record.id)
            })
            .cloned();
        let mut waiting = match planned {
            Some(change) => change,
            None => match records::waiting_add(self.pool, &record.id).await? {
                Some(change) => change,
                None => return Ok(()),
            },
        };
        let near_miss = if record.target.as_deref() == Some("team") {
            None
        } else {
            near_miss.or_else(|| waiting.detail["nearMiss"].as_str().map(str::to_owned))
        };
        let candidate = Candidate {
            excluded_ids: std::slice::from_ref(&record.id),
            target: record.target.as_deref(),
            text: record.text.clone(),
            qualifiers: &record.qualifiers,
            evidence: &record.evidence,
            sources: if record.target.as_deref() == Some("team") {
                self.team_sources(&record.evidence).await?
            } else {
                self.sources(held_in(&record.evidence)).await?
            },
            near_miss: near_miss.clone(),
        };
        match self.comprehend(candidate, plan).await {
            Ok(Comprehended::Waiting) => return Ok(()),
            Ok(Comprehended::Passed {
                text,
                detail,
                cases,
            }) => {
                for (episode, applies, bot, model) in cases {
                    plan.cases.push((
                        record.id.clone(),
                        waiting.id.clone(),
                        episode,
                        applies,
                        bot,
                        model,
                    ));
                }
                waiting.status = "proposed".to_owned();
                waiting.detail = with_near_miss(detail, near_miss.as_deref());
                waiting.text = Some(text.clone());
                record.text = text;
                record.status = "proposed".to_owned();
            }
            Err(Stop::Drop(reason)) => {
                waiting.status = "dropped".to_owned();
                waiting.reason = Some(reason);
                record.status = "dropped".to_owned();
            }
            Err(other) => return Err(other),
        }
        plan.settled.push((waiting, record.text.clone()));
        Ok(())
    }

    /// Proposes that `retired`, a Guidance item of `issue`, return now that its Issue recurs,
    /// with the Observations that show it; it applies with undo.
    async fn return_retired(
        &self,
        retired: DerivedRecord,
        issue: &str,
        evidence: Vec<String>,
        plan: &mut Plan,
    ) -> Checked<()> {
        supported_record(&retired)?;
        self.edit_unblocked("return", std::slice::from_ref(&retired.id), &evidence)
            .await?;
        let mut change = self.change("return", "proposed");
        change.record_id = Some(retired.id.clone());
        change.base_version = Some(retired.version);
        change.text = Some(retired.text.clone());
        change.evidence = evidence;
        change.reason = Some(format!("its Issue recurs: {issue}"));
        plan.changes.push(change);
        plan.operations += 1;
        Ok(())
    }

    /// Whether the runtime model failed a case of item `record_id`'s newest suite run under it;
    /// such an item does not return as it is, and a fresh add is tested instead.
    async fn misread_now(&self, record_id: &str) -> Checked<bool> {
        let cases = records::cases(self.pool, record_id).await?;
        let model = &self
            .routes
            .get(self.scope_bot)
            .map_err(|e| Stop::Defer(e.to_string()))?
            .choice
            .model;
        Ok(cases
            .iter()
            .rev()
            .take_while(|case| case.model == *model)
            .any(|case| !case.passed))
    }

    /// Only one new item per Issue and target can be pending at a time.
    async fn one_new_per_issue(
        &self,
        issue: &str,
        target: Option<&str>,
        plan: &Plan,
    ) -> Checked<()> {
        let target_key = target.unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG);
        let same_target = |other: Option<&str>| {
            other.unwrap_or(rushdino_agent::agent_manager::MAIN_BOT_SLUG) == target_key
        };
        let same = |other: Option<&str>| {
            other.is_some_and(|other| checks::normalize(other) == checks::normalize(issue))
        };
        let refused = || {
            Err(Stop::Drop(format!(
                "at most one new Guidance item per Issue enters each Epoch; \"{issue}\" already \
                 has one"
            )))
        };
        if plan.records.iter().any(|record| {
            record.kind == "guidance"
                && same_target(record.target.as_deref())
                && same(record.issue.as_deref())
        }) {
            return refused();
        }
        if plan.changes.iter().any(|change| {
            change.operation == "return"
                && change
                    .reason
                    .as_deref()
                    .is_some_and(|reason| same(reason.strip_prefix("its Issue recurs: ")))
        }) {
            return refused();
        }
        for record in records::current(self.pool).await? {
            if record.kind != "guidance"
                || !same_target(record.target.as_deref())
                || !same(record.issue.as_deref())
            {
                continue;
            }
            if record.status != "active" {
                return refused();
            }
        }
        Ok(())
    }
}

/// Classification used by both admission and the proposal prompt. Unknown sources stay unknown.
#[derive(Debug)]
pub(crate) enum TeamSource {
    Bot(String),
    Operational,
    Space,
    Unknown,
}

pub(crate) async fn team_source(
    pool: &SqlitePool,
    observation: &Observation,
) -> Result<TeamSource> {
    use rushdino_agent::observations::Provenance;
    let scope = infer_memory_scope(pool, "memory", None, &[observation]).await?;
    if scope.starts_with("project:") {
        return Ok(TeamSource::Space);
    }
    if observation.provenance == Provenance::System {
        let Some(id) = observation.source_id.strip_prefix("dream:tool:") else {
            return Ok(TeamSource::Unknown);
        };
        if observation.signal.as_deref() != Some("tool_failed")
            || observation.kind != rushdino_agent::observations::ObservationKind::Trace
        {
            return Ok(TeamSource::Unknown);
        }
        let valid: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tool_invocations WHERE id=?1 AND status='failed' AND tool_call_id=?2 AND conversation_id IS ?3)")
            .bind(id).bind(observation.evidence.tool_call_id.as_deref()).bind(observation.evidence.conversation_id.as_deref()).fetch_one(pool).await?;
        return Ok(if valid {
            TeamSource::Operational
        } else {
            TeamSource::Unknown
        });
    }
    if observation.provenance != Provenance::User {
        return Ok(TeamSource::Unknown);
    }
    let explicit = observation
        .evidence
        .agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty());
    let conversation = observation.evidence.conversation_id.as_deref();
    let mut attributed: Option<String> = None;
    if let Some(id) = conversation {
        let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT kind, source, owner_id, parent_id FROM conversations WHERE id=?1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await?;
        if let Some((kind, source, owner, parent)) = row {
            if owner == "local" && kind == "user" && parent.is_none() {
                if (source == "desktop" && id == "desktop") || source == "session" {
                    attributed = Some(rushdino_common::bot_identity::main_id(pool).await?);
                } else if source == "desktop_peer" {
                    attributed = id
                        .strip_prefix("desktop-peer:")
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned);
                } else if source == "telegram_dm" {
                    if let Some(bot) = id
                        .strip_prefix("telegram-dm:")
                        .and_then(|rest| rest.split(':').next())
                    {
                        if rushdino_agent::operator_chat::is_dm(bot, id) {
                            attributed = Some(bot.to_owned());
                        }
                    }
                }
            } else if kind == "agent" {
                attributed = crate::idle_gate::inbox_bot_id(id).map(str::to_owned);
            }
        }
    }
    if explicit.is_some_and(|id| attributed.as_deref().is_some_and(|found| found != id)) {
        return Ok(TeamSource::Unknown);
    }
    let Some(bot) = attributed else {
        return Ok(TeamSource::Unknown);
    };
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1)")
        .bind(&bot)
        .fetch_one(pool)
        .await?;
    Ok(if exists {
        TeamSource::Bot(bot)
    } else {
        TeamSource::Unknown
    })
}

/// Infers `derived_records.memory_scope` (`general`, `project:<id>`, or `bot:<id>`) from
/// target and supporting Observations.
pub(crate) async fn infer_memory_scope(
    pool: &SqlitePool,
    kind: &str,
    target: Option<&str>,
    evidence: &[&Observation],
) -> Result<String> {
    if kind == "guidance" {
        if let Some(bot_id) = checks::guidance_agent_id(target) {
            return Ok(rushdino_agent::memory_scope::bot_scope(bot_id));
        }
    }
    if evidence.is_empty() {
        return Ok(rushdino_agent::memory_scope::GENERAL.to_owned());
    }

    let mut space_ids = HashSet::new();
    let mut all_have_space = true;
    for observation in evidence {
        let Some(conversation_id) = observation.evidence.conversation_id.as_deref() else {
            all_have_space = false;
            break;
        };
        let found =
            rushdino_agent::memory_scope::space_for_conversation(pool, conversation_id).await?;
        let Some(space_id) = found.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
            all_have_space = false;
            break;
        };
        space_ids.insert(space_id);
    }
    if all_have_space && space_ids.len() == 1 {
        if let Some(space_id) = space_ids.into_iter().next() {
            return Ok(rushdino_agent::memory_scope::project_scope(&space_id));
        }
    }

    let main_id = rushdino_common::bot_identity::main_id(pool).await?;
    let mut bot_ids = HashSet::new();
    let mut all_same_peer_bot = true;
    for observation in evidence {
        let candidate = observation
            .evidence
            .agent_id
            .as_deref()
            .filter(|id| !id.trim().is_empty() && *id != main_id)
            .or_else(|| {
                observation
                    .evidence
                    .conversation_id
                    .as_deref()
                    .and_then(idle_gate::inbox_bot_id)
                    .filter(|id| *id != main_id)
            });
        let Some(bot_id) = candidate else {
            all_same_peer_bot = false;
            break;
        };
        bot_ids.insert(bot_id.to_owned());
    }
    if all_same_peer_bot && bot_ids.len() == 1 {
        if let Some(bot_id) = bot_ids.into_iter().next() {
            return Ok(rushdino_agent::memory_scope::bot_scope(&bot_id));
        }
    }

    Ok(rushdino_agent::memory_scope::GENERAL.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_agent::observations::{Evidence, ObservationKind, Provenance};

    #[tokio::test]
    async fn peer_space_file_observation_stays_in_project_scope_and_is_blocked_from_team_guidance()
    {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp-doc', 'Docs', '/tmp/docs')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
             VALUES ('sf1', 'sp-doc', 'spec.md', 'conv-sf1', 'space-file-sf1')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO conversations (id, kind, source, owner_id, title, parent_id, created_at, updated_at) \
             VALUES ('subagent:r1', 'agent', 'subagent:fresh', 'local', 'Sub', 'inbox-scout@conv-sf1', 'now', 'now')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let make_obs = |conv: &str, agent: Option<&str>| Observation {
            id: "o1".to_owned(),
            sequence: 1,
            source_id: "s1".to_owned(),
            provenance: Provenance::User,
            kind: ObservationKind::Feedback,
            signal: None,
            content: "space note".to_owned(),
            evidence: Evidence {
                conversation_id: Some(conv.to_owned()),
                agent_id: agent.map(str::to_owned),
                ..Evidence::default()
            },
            created_at: "2026-12-03T00:00:00Z".to_owned(),
        };

        let peer_obs = make_obs("inbox-scout@conv-sf1", Some("scout"));
        assert_eq!(
            infer_memory_scope(&pool, "memory", None, &[&peer_obs])
                .await
                .unwrap(),
            "project:sp-doc"
        );
        assert!(matches!(
            team_source(&pool, &peer_obs).await.unwrap(),
            TeamSource::Space
        ));

        let main_obs = make_obs("conv-sf1", None);
        assert_eq!(
            infer_memory_scope(&pool, "memory", None, &[&main_obs, &peer_obs])
                .await
                .unwrap(),
            "project:sp-doc"
        );

        let subagent_obs = make_obs("subagent:r1", Some("scout"));
        assert_eq!(
            infer_memory_scope(&pool, "memory", None, &[&subagent_obs])
                .await
                .unwrap(),
            "project:sp-doc"
        );
        assert!(matches!(
            team_source(&pool, &subagent_obs).await.unwrap(),
            TeamSource::Space
        ));

        // Archiving the space_files row must keep Space provenance fenced.
        sqlx::query("UPDATE space_files SET archived_at = '2026-12-22T00:00:00Z' WHERE id = 'sf1'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            infer_memory_scope(&pool, "memory", None, &[&peer_obs])
                .await
                .unwrap(),
            "project:sp-doc"
        );
        assert!(matches!(
            team_source(&pool, &peer_obs).await.unwrap(),
            TeamSource::Space
        ));
        assert_eq!(
            infer_memory_scope(&pool, "memory", None, &[&subagent_obs])
                .await
                .unwrap(),
            "project:sp-doc"
        );
        assert!(matches!(
            team_source(&pool, &subagent_obs).await.unwrap(),
            TeamSource::Space
        ));
    }
}
