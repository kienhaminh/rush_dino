use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    checks,
    comprehend::{Candidate, Comprehended},
    records::DerivedRecord,
};

use super::{
    guards::{
        cited_ids, claim_of, held_in, kept_qualifiers, near_miss_of, record_of, supported_record,
        text_of,
    },
    Checked, Consolidator, Labels, Plan, Proposed, Stop,
};

impl Consolidator<'_> {
    pub(super) async fn merge(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let inputs: Vec<DerivedRecord> = proposed
            .records
            .iter()
            .map(|label| record_of(Some(label), labels, known))
            .collect::<Checked<_>>()?;
        let [first, rest @ ..] = inputs.as_slice() else {
            return Err(Stop::Drop("a merge joins at least two records".to_owned()));
        };
        if rest.is_empty() {
            return Err(Stop::Drop("a merge joins at least two records".to_owned()));
        }
        for input in &inputs {
            supported_record(input)?;
        }
        if first.kind == "guidance" && rest.iter().any(|other| other.target != first.target) {
            return Err(Stop::Drop(
                "a Guidance merge requires the same target for every input".to_owned(),
            ));
        }
        let input_ids: Vec<String> = inputs.iter().map(|input| input.id.clone()).collect();
        self.edit_unblocked("merge", &input_ids, &cited_ids(proposed, labels)?)
            .await?;
        if rest.iter().any(|other| other.kind != first.kind) {
            return Err(Stop::Drop(
                "a merge never joins Memory and Guidance".to_owned(),
            ));
        }
        if rest
            .iter()
            .any(|other| other.memory_scope != first.memory_scope)
        {
            return Err(Stop::Drop(
                "a merge never joins records from different memory scopes".to_owned(),
            ));
        }
        if rest.iter().any(|other| {
            [
                (&other.polarity, &first.polarity),
                (&other.conditions, &first.conditions),
                (&other.claim_scope, &first.claim_scope),
            ]
            .iter()
            .any(|(left, right)| checks::normalize(left) != checks::normalize(right))
        }) {
            return Err(Stop::Drop(
                "a merge joins only claims of equal polarity, conditions and scope".to_owned(),
            ));
        }
        let text = text_of(proposed, &first.kind)?;
        let mut qualifiers: Vec<String> = Vec::new();
        let mut evidence: Vec<String> = Vec::new();
        for input in &inputs {
            for qualifier in &input.qualifiers {
                if !qualifiers.contains(qualifier) {
                    qualifiers.push(qualifier.clone());
                }
            }
            for id in &input.evidence {
                if !evidence.contains(id) {
                    evidence.push(id.clone());
                }
            }
        }
        kept_qualifiers(&qualifiers, &text)?;
        let mut observations = self.observations(&evidence).await?;
        observations.sort_by_key(|observation| observation.sequence);
        if first.target.as_deref() == Some("team")
            && !self
                .team_evidence(&observations.iter().collect::<Vec<_>>())
                .await?
        {
            return Err(Stop::Drop(
                "team Guidance needs attributable evidence".to_owned(),
            ));
        }
        evidence = observations
            .iter()
            .map(|observation| observation.id.clone())
            .collect();
        let sources = if first.target.as_deref() == Some("team") {
            self.team_sources(&evidence).await?
        } else {
            self.sources(if first.kind == "guidance" {
                held_in(&evidence)
            } else {
                &evidence
            })
            .await?
        };
        self.faithful(&text, &sources).await?;
        let id = Uuid::new_v4().to_string();
        let mut text = text;
        let mut comprehension = None;
        if first.kind == "guidance" {
            let candidate = Candidate {
                excluded_ids: &input_ids,
                target: first.target.as_deref(),
                text,
                qualifiers: &qualifiers,
                evidence: &evidence,
                sources,
                near_miss: near_miss_of(proposed, labels)?,
            };
            let Comprehended::Passed {
                text: passed,
                detail,
                cases,
            } = self.comprehend(candidate, plan).await?
            else {
                return Err(Stop::Drop(
                    "merged Guidance needs two episodes and a near-miss for its comprehension test"
                        .to_owned(),
                ));
            };
            text = passed;
            comprehension = Some((detail, cases));
        }
        let now = Utc::now().to_rfc3339();
        let merged = DerivedRecord {
            id,
            text: text.clone(),
            qualifiers,
            evidence: evidence.clone(),
            status: "proposed".to_owned(),
            version: 0,
            created_at: now.clone(),
            updated_at: now,
            ..first.clone()
        };
        let mut change = self.change("merge", "proposed");
        change.record_id = Some(merged.id.clone());
        change.base_version = Some(0);
        change.inputs = input_ids;
        change.detail = json!({"inputVersions": versions(&inputs)});
        if let Some((detail, cases)) = comprehension {
            change.detail["comprehension"] = detail;
            for (episode, applies, bot, model) in cases {
                plan.cases.push((
                    merged.id.clone(),
                    change.id.clone(),
                    episode,
                    applies,
                    bot,
                    model,
                ));
            }
        }
        change.text = Some(text);
        change.evidence = evidence;
        plan.changes.push(change);
        known.push(merged.clone());
        plan.records.push(merged);
        plan.operations += 1;
        Ok(())
    }

    pub(super) async fn split(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &mut Vec<DerivedRecord>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let input = record_of(proposed.record.as_deref(), labels, known)?;
        supported_record(&input)?;
        if proposed.parts.len() < 2 {
            return Err(Stop::Drop("a split yields at least two records".to_owned()));
        }
        self.edit_unblocked(
            "split",
            std::slice::from_ref(&input.id),
            &cited_ids(proposed, labels)?,
        )
        .await?;
        let sources = if input.target.as_deref() == Some("team") {
            self.team_sources(&input.evidence).await?
        } else {
            self.sources(if input.kind == "guidance" {
                held_in(&input.evidence)
            } else {
                &input.evidence
            })
            .await?
        };
        let now = Utc::now().to_rfc3339();
        let mut parts = Vec::new();
        let mut comprehension = Vec::new();
        for part in &proposed.parts {
            let mut text = text_of(part, &input.kind)?;
            self.faithful(&text, &sources).await?;
            let claim = self.registered(claim_of(part, Some(&input))?).await?;
            if input.target.as_deref() == Some("team") && claim.scope != "global" {
                return Err(Stop::Drop(
                    "team Guidance requires global claim scope".to_owned(),
                ));
            }
            let id = Uuid::new_v4().to_string();
            let qualifiers = checks::qualifiers_at_add(&text, &part.qualifiers);
            if input.kind == "guidance" {
                let candidate = Candidate {
                    excluded_ids: std::slice::from_ref(&input.id),
                    target: input.target.as_deref(),
                    text,
                    qualifiers: &qualifiers,
                    evidence: &input.evidence,
                    sources: sources.clone(),
                    near_miss: near_miss_of(part, labels)?,
                };
                let Comprehended::Passed {
                    text: passed,
                    detail,
                    cases,
                } = self.comprehend(candidate, plan).await?
                else {
                    return Err(Stop::Drop("each split Guidance item needs two episodes and a near-miss for its comprehension test".to_owned()));
                };
                text = passed;
                comprehension.push((id.clone(), detail, cases));
            }
            parts.push(DerivedRecord {
                id,
                subject: claim.subject,
                attribute: claim.attribute,
                claim_scope: claim.scope,
                polarity: claim.polarity,
                conditions: claim.conditions,
                qualifiers,
                text,
                status: "proposed".to_owned(),
                version: 0,
                created_at: now.clone(),
                updated_at: now.clone(),
                ..input.clone()
            });
        }
        let joined: Vec<&str> = parts.iter().map(|part| part.text.as_str()).collect();
        kept_qualifiers(&input.qualifiers, &joined.join("\n"))?;
        let mut change = self.change("split", "proposed");
        change.record_id = parts.first().map(|part| part.id.clone());
        change.base_version = Some(0);
        change.inputs = vec![input.id.clone()];
        change.detail = json!({
            "parts": parts.iter().map(|part| part.id.clone()).collect::<Vec<_>>(),
            "inputVersions": versions(std::slice::from_ref(&input)),
        });
        change.evidence = input.evidence.clone();
        for (id, detail, cases) in comprehension {
            change.detail["comprehension"][&id] = detail;
            for (episode, applies, bot, model) in cases {
                plan.cases
                    .push((id.clone(), change.id.clone(), episode, applies, bot, model));
            }
        }
        plan.changes.push(change);
        known.extend(parts.iter().cloned());
        plan.records.extend(parts);
        plan.operations += 1;
        Ok(())
    }
}

fn versions(records: &[DerivedRecord]) -> Value {
    Value::Object(
        records
            .iter()
            .map(|record| (record.id.clone(), Value::from(record.version)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc};

    use super::*;

    fn memory_record(id: &str, scope: &str) -> DerivedRecord {
        DerivedRecord {
            id: id.to_owned(),
            kind: "memory".to_owned(),
            subject: "repo".to_owned(),
            attribute: "pkg_manager".to_owned(),
            claim_scope: "global".to_owned(),
            memory_scope: scope.to_owned(),
            polarity: "positive".to_owned(),
            conditions: String::new(),
            issue: None,
            target: None,
            tier: "short_term".to_owned(),
            qualifiers: Vec::new(),
            text: "Uses pnpm".to_owned(),
            evidence: vec!["obs-1".to_owned()],
            status: "active".to_owned(),
            version: 1,
            created_at: "2026-12-01T00:00:00Z".to_owned(),
            updated_at: "2026-12-01T00:00:00Z".to_owned(),
        }
    }

    #[tokio::test]
    async fn merge_rejects_records_from_different_memory_scopes() {
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let provider =
            rushdino_providers::Provider::OpenRouter(rushdino_providers::CompletionsProvider::new(
                "http://127.0.0.1:9".to_owned(),
                "noop".to_owned(),
                None,
                Some("openrouter".to_owned()),
            ));
        let choice = rushdino_agent::background_model::BackgroundChoice {
            provider: Arc::new(provider),
            provider_name: "openrouter".into(),
            profile_id: None,
            model: "noop".into(),
        };
        let judge = crate::judge::DreamJudge::new(None, None, &choice.provider, "noop");
        let main = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
        let routes = crate::routing::DreamRoutes::single_for_test(&main, &choice, judge);
        let consolidator = Consolidator {
            pool: &pool,
            routes: &routes,
            scope_bot: &main,
            base_prompt: "",
            dream_id: "dream",
            max_operations: 10,
            token_budget: 10_000,
            pin_max_chars: 200,
            idle_commit_cooldown_minutes: 15,
            calibration_tripped: false,
        };
        let mut known = vec![
            memory_record("r1", "project:space-a"),
            memory_record("r2", "project:space-b"),
        ];
        let mut record_labels = HashMap::new();
        record_labels.insert("R1".to_owned(), "r1".to_owned());
        record_labels.insert("R2".to_owned(), "r2".to_owned());
        let labels = Labels {
            observations: HashMap::new(),
            records: record_labels,
            pins: HashMap::new(),
            requests: HashMap::new(),
        };
        let proposed = Proposed {
            op: "merge".to_owned(),
            records: vec!["R1".to_owned(), "R2".to_owned()],
            text: Some("Uses pnpm".to_owned()),
            ..Proposed::default()
        };
        let mut plan = Plan::default();
        let result = consolidator
            .merge(&proposed, &labels, &mut known, &mut plan)
            .await;
        match result {
            Err(Stop::Drop(reason)) => assert!(reason.contains("memory scope"), "{reason}"),
            Ok(()) => panic!("cross-scope merge must be rejected"),
            Err(_) => panic!("expected Stop::Drop for cross-scope merge"),
        }
    }
}
