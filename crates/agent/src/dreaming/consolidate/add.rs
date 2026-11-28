use chrono::Utc;
use serde_json::json;
use uuid::Uuid;

use crate::dreaming::{
    checks::{self, Relation},
    comprehend::{Candidate, Comprehended},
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
        if kind == "guidance" && !checks::guidance_target_supported(target.as_deref()) {
            return Err(Stop::Drop(format!(
                "Guidance target {} is not supported for delivery in this scope",
                target.as_deref().unwrap_or("<missing>")
            )));
        }
        let near_miss = near_miss_of(proposed, labels)?;
        let ids: Vec<String> = evidence
            .iter()
            .map(|observation| observation.id.clone())
            .collect();
        let mut collisions = Vec::new();
        for record in known.iter_mut().filter(|record| record.kind == kind) {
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
            self.one_new_per_issue(issue, plan).await?;
            if let Some(retired) = records::retired_of_issue(self.pool, self.scope, issue).await? {
                if !self.misread_now(&retired.id).await? {
                    return self.return_retired(retired, issue, ids, plan).await;
                }
            }
        }
        let written_from = if kind == "guidance" {
            held_in(&evidence)
        } else {
            &evidence[..]
        };
        self.faithful(&text, &contents(written_from)).await?;
        let id = Uuid::new_v4().to_string();
        let qualifiers = checks::qualifiers_at_add(&text, &proposed.qualifiers);
        let (status, text, detail, cases) = if kind == "guidance" {
            let candidate = Candidate {
                excluded_ids: std::slice::from_ref(&id),
                text: text.clone(),
                qualifiers: &qualifiers,
                evidence: &ids,
                sources: contents(written_from),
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
            scope: self.scope.as_str().to_owned(),
            kind,
            subject: claim.subject.trim().to_owned(),
            attribute: claim.attribute.trim().to_owned(),
            claim_scope: claim.scope.clone(),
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
        change.text = Some(text);
        for (episode, applies) in cases {
            plan.cases
                .push((record.id.clone(), change.id.clone(), episode, applies));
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

    /// Tests waiting Guidance `record` now that it has another episode; it is proposed when it
    /// passes and dropped when it keeps failing, while the evidence stays attached.
    async fn test_waiting(
        &self,
        record: &mut DerivedRecord,
        near_miss: Option<String>,
        plan: &mut Plan,
    ) -> Checked<()> {
        supported_record(record)?;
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
        let stored = waiting.detail["nearMiss"].as_str().map(str::to_owned);
        let near_miss = near_miss.or(stored);
        let candidate = Candidate {
            excluded_ids: std::slice::from_ref(&record.id),
            text: record.text.clone(),
            qualifiers: &record.qualifiers,
            evidence: &record.evidence,
            sources: self.sources(held_in(&record.evidence)).await?,
            near_miss: near_miss.clone(),
        };
        match self.comprehend(candidate, plan).await {
            Ok(Comprehended::Waiting) => return Ok(()),
            Ok(Comprehended::Passed {
                text,
                detail,
                cases,
            }) => {
                for (episode, applies) in cases {
                    plan.cases
                        .push((record.id.clone(), waiting.id.clone(), episode, applies));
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
        Ok(cases
            .iter()
            .rev()
            .take_while(|case| case.model == self.model)
            .any(|case| !case.passed))
    }

    /// Refuses a new Guidance item for `issue` while another of that Issue is new in this
    /// batch, waits for a test, or is active but not yet carried by Main's newest
    /// Epoch: at most one new item per Issue enters each Epoch, so its effect stays
    /// attributable.
    async fn one_new_per_issue(&self, issue: &str, plan: &Plan) -> Checked<()> {
        let same = |other: Option<&str>| {
            other.is_some_and(|other| checks::normalize(other) == checks::normalize(issue))
        };
        let refused = || {
            Err(Stop::Drop(format!(
                "at most one new Guidance item per Issue enters each Epoch; \"{issue}\" already \
                 has one"
            )))
        };
        if plan
            .records
            .iter()
            .any(|record| record.kind == "guidance" && same(record.issue.as_deref()))
        {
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
        let carried = records::global_guidance_section(self.pool, "main").await?;
        for record in records::current(self.pool, self.scope).await? {
            if record.kind != "guidance" || !same(record.issue.as_deref()) {
                continue;
            }
            let shown = format!("- {}", record.text);
            if record.status != "active" || !carried.lines().any(|line| line.trim() == shown) {
                return refused();
            }
        }
        Ok(())
    }
}
