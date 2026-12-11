use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::dreaming::{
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
