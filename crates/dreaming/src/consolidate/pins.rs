//! Pinned instruction maintenance (docs/features/memory.md): a dream may rephrase, retire or
//! delete an active pin, never create one. A rewrite must keep every negation of the user's own
//! words and say exactly what they said, and a retire or delete must rest only on the user's own
//! words withdrawing or contradicting it. Every change keeps the pin as it was for undo.
//!
//! There is no merge: active pins are unique on their claim key, so two active pins are never
//! duplicates of one instruction, and joining pins of different keys would leave the merged
//! words outside the key that a newer pin supersedes.
use serde_json::json;

use super::{
    checks, cited, cited_ids, contents, Checked, Consolidator, Labels, Plan, Proposed, Stop,
};
use rushdino_agent::observations::Provenance;

impl Consolidator<'_> {
    /// Plans `pin_*` operation `proposed` against the active pins the dream was shown.
    pub(super) async fn pin_change(
        &self,
        proposed: &Proposed,
        labels: &Labels<'_>,
        plan: &mut Plan,
    ) -> Checked<()> {
        let Some(label) = proposed.pin.as_ref() else {
            return Err(Stop::Drop(
                "a pin operation names its pinned instruction".to_owned(),
            ));
        };
        let pin = labels
            .pins
            .get(label)
            .ok_or_else(|| Stop::Drop(format!("{label} is not an active pinned instruction")))?;
        if plan
            .changes
            .iter()
            .filter(|change| change.status == "proposed")
            .any(|change| change.inputs.contains(&pin.id))
        {
            return Err(Stop::Drop(
                "this batch already changes that pinned instruction".to_owned(),
            ));
        }
        let ids = vec![pin.id.clone()];
        let mut change = self.change(&proposed.op, "proposed");
        match proposed.op.as_str() {
            "pin_rephrase" => {
                let text = proposed
                    .text
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .ok_or_else(|| Stop::Drop("a rewrite of a pin gives its text".to_owned()))?;
                if text == pin.text {
                    return Err(Stop::Drop("the pin already reads so".to_owned()));
                }
                if text.chars().count() > self.pin_max_chars {
                    return Err(Stop::Drop(format!(
                        "a pinned instruction is at most {} characters",
                        self.pin_max_chars
                    )));
                }
                let original = &pin.original_text;
                let kept = checks::qualifiers_at_add(original, &[]);
                if let Some(lost) = checks::lost_qualifier(&kept, text) {
                    return Err(Stop::Drop(format!(
                        "the rewrite drops \"{lost}\" from the user's words"
                    )));
                }
                change.evidence = cited_ids(proposed, labels)?;
                self.edit_unblocked(&proposed.op, &ids, &change.evidence)
                    .await?;
                self.faithful(text, std::slice::from_ref(original)).await?;
                // Faithful both ways: the rewrite adds nothing and leaves out nothing.
                match self.faithful(original, &[text.to_owned()]).await {
                    Err(Stop::Drop(_)) => {
                        return Err(Stop::Drop(
                            "the rewrite leaves out part of the user's words".to_owned(),
                        ))
                    }
                    other => other?,
                }
                change.text = Some(text.to_owned());
            }
            "pin_retire" | "pin_delete" => {
                let reason = proposed
                    .reason
                    .clone()
                    .filter(|reason| !reason.trim().is_empty())
                    .ok_or_else(|| {
                        Stop::Drop("a pin retire or delete gives its reason".to_owned())
                    })?;
                let evidence = cited(&proposed.evidence, labels)?;
                if evidence
                    .iter()
                    .any(|observation| observation.provenance != Provenance::User)
                {
                    return Err(Stop::Drop(
                        "a pinned instruction is retired or deleted only on the user's own words"
                            .to_owned(),
                    ));
                }
                // The user's words must withdraw or contradict this pin, not just exist.
                let withdrawn = format!(
                    "The user no longer wants this instruction followed: {}",
                    pin.text
                );
                match self.faithful(&withdrawn, &contents(&evidence)).await {
                    Err(Stop::Drop(_)) => {
                        return Err(Stop::Drop(
                            "the cited words do not withdraw this pinned instruction".to_owned(),
                        ))
                    }
                    other => other?,
                }
                change.evidence = evidence
                    .iter()
                    .map(|observation| observation.id.clone())
                    .collect();
                self.edit_unblocked(&proposed.op, &ids, &change.evidence)
                    .await?;
                change.reason = Some(reason);
                // The removed words stay in the changelog.
                change.text = Some(pin.text.clone());
            }
            other => return Err(Stop::Drop(format!("{other} is not an operation"))),
        }
        change.detail = json!({
            "pinVersions": {pin.id.as_str(): pin.updated_at},
            "originalText": [pin.original_text],
        });
        change.pin_id = Some(pin.id.clone());
        change.inputs = ids;
        plan.changes.push(change);
        plan.operations += 1;
        Ok(())
    }
}
