use serde_json::json;

use crate::{
    comprehend::{Candidate, Comprehended},
    records::DerivedRecord,
};

use super::{
    guards::{
        active_record_of, cited, cited_optional, claim_of_record, contents, held_in,
        kept_qualifiers, near_miss_of, record_of, supported_record, supports_guidance, text_of,
    },
    Checked, Consolidator, Labels, Plan, Proposed, Stop,
};

impl Consolidator<'_> {
    pub(super) async fn rephrase(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &[DerivedRecord],
        plan: &mut Plan,
    ) -> Checked<()> {
        let record = active_record_of(proposed.record.as_deref(), labels, known)?;
        supported_record(&record)?;
        let text = text_of(proposed, &record.kind)?;
        kept_qualifiers(&record.qualifiers, &text)?;
        let mut evidence = cited_optional(&proposed.evidence, labels)?;
        if !evidence.is_empty() {
            let inferred = self
                .effective_memory_scope(&record.kind, record.target.as_deref(), &evidence)
                .await?;
            if inferred != record.memory_scope {
                return Err(Stop::Drop(
                    "a rephrase cannot attach observations from a different memory scope"
                        .to_owned(),
                ));
            }
        }
        if record.kind == "guidance" {
            supports_guidance(&evidence)?;
        }
        let cited_ids: Vec<String> = evidence.iter().map(|o| o.id.clone()).collect();
        self.unblocked(&claim_of_record(&record), &cited_ids)
            .await?;
        evidence.sort_by_key(|observation| observation.sequence);
        let new: Vec<String> = evidence
            .iter()
            .map(|observation| observation.id.clone())
            .collect();
        let mut all = record.evidence.clone();
        all.extend(
            new.iter()
                .filter(|id| !record.evidence.contains(id))
                .cloned(),
        );
        if record.target.as_deref() == Some("team") {
            let observations = self.observations(&all).await?;
            if !self
                .team_evidence(&observations.iter().collect::<Vec<_>>())
                .await?
            {
                return Err(Stop::Drop(
                    "team Guidance needs attributable evidence".to_owned(),
                ));
            }
        }
        let written_from = if record.kind == "guidance" {
            held_in(&all)
        } else {
            &all[..]
        };
        let sources = if record.target.as_deref() == Some("team") {
            self.team_sources(&all).await?
        } else {
            self.sources(written_from).await?
        };
        self.faithful(&text, &sources).await?;
        let mut change = self.change("rephrase", "proposed");
        let mut text = text;
        if record.kind == "guidance" {
            let candidate = Candidate {
                excluded_ids: std::slice::from_ref(&record.id),
                target: record.target.as_deref(),
                text,
                qualifiers: &record.qualifiers,
                evidence: &all,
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
                    "a rephrased Guidance item needs two episodes and a near-miss for its \
                     comprehension test"
                        .to_owned(),
                ));
            };
            text = passed;
            change.detail = detail;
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
        }
        change.record_id = Some(record.id.clone());
        change.base_version = Some(record.version);
        change.text = Some(text);
        change.evidence = new;
        plan.changes.push(change);
        plan.operations += 1;
        Ok(())
    }

    pub(super) async fn status_change(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &[DerivedRecord],
        plan: &mut Plan,
    ) -> Checked<()> {
        let record = active_record_of(proposed.record.as_deref(), labels, known)?;
        let mut change = self.change(&proposed.op, "proposed");
        if proposed.op == "reclassify" {
            let tier = proposed
                .tier
                .as_deref()
                .filter(|tier| matches!(*tier, "short_term" | "long_term"))
                .ok_or_else(|| {
                    Stop::Drop("a reclassify names short_term or long_term".to_owned())
                })?;
            change.detail = json!({"tier": tier});
        } else {
            let reason = proposed
                .reason
                .clone()
                .filter(|reason| !reason.trim().is_empty())
                .ok_or_else(|| Stop::Drop(format!("a {} gives its reason", proposed.op)))?;
            // Taking text out of prompts rests on evidence, and Guidance only on the user's or
            // a system signal's.
            let cited = cited(&proposed.evidence, labels)?;
            if record.kind == "guidance" {
                supports_guidance(&cited)?;
            }
            // The evidence must withdraw or contradict this record, not just exist.
            let withdrawn = format!(
                "This no longer holds or is no longer wanted: {}",
                record.text
            );
            match self.faithful(&withdrawn, &contents(&cited)).await {
                Err(Stop::Drop(_)) => {
                    return Err(Stop::Drop(
                        "the cited Observations do not withdraw this record".to_owned(),
                    ))
                }
                other => other?,
            }
            let evidence: Vec<String> = cited
                .iter()
                .map(|observation| observation.id.clone())
                .collect();
            self.edit_unblocked(&proposed.op, std::slice::from_ref(&record.id), &evidence)
                .await?;
            change.reason = Some(reason);
            change.evidence = evidence;
            if proposed.op == "delete" {
                // The removed text stays in the changelog.
                change.text = Some(record.text.clone());
            }
        }
        change.record_id = Some(record.id.clone());
        change.base_version = Some(record.version);
        plan.changes.push(change);
        plan.operations += 1;
        Ok(())
    }

    pub(super) fn flag_conflict(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        known: &[DerivedRecord],
        plan: &mut Plan,
    ) -> Checked<()> {
        let records: Vec<DerivedRecord> = proposed
            .records
            .iter()
            .map(|label| record_of(Some(label), labels, known))
            .collect::<Checked<_>>()?;
        if records.len() < 2 {
            return Err(Stop::Drop("a conflict names two records".to_owned()));
        }
        let mut change = self.change("flag_conflict", "logged");
        change.record_id = Some(records[0].id.clone());
        change.inputs = records.iter().map(|record| record.id.clone()).collect();
        change.reason = proposed.reason.clone();
        plan.changes.push(change);
        plan.operations += 1;
        Ok(())
    }
}
