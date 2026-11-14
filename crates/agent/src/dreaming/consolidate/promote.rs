//! Promotion (ADR 0035): the dream writes Memory directly only when the user stated the claim in
//! Main; otherwise the change is proposed for approval, and it applies once the user states it
//! in Main.
use super::{Checked, Consolidator, Plan};
use crate::{
    dreaming::{
        checks,
        records::{self, DerivedRecord, DreamChange},
    },
    observations::{Observation, Provenance},
};

/// Where the user evidence of a claim comes from.
#[derive(Default)]
pub(super) struct Origin {
    /// The user said it in Main.
    pub stated: bool,
}

impl Origin {
    /// The origin of `evidence`: stated when any of it is the user's own words.
    pub fn of(evidence: &[&Observation]) -> Self {
        Self {
            stated: evidence
                .iter()
                .any(|observation| observation.provenance == Provenance::User),
        }
    }
}

impl Consolidator<'_> {
    /// Gates Memory `change` of `record` by its `origin`: applied when stated in Main,
    /// otherwise proposed for approval.
    pub(super) fn gate_memory(
        change: &mut DreamChange,
        record: &DerivedRecord,
        text: &str,
        origin: &Origin,
    ) {
        change.gated(checks::waits_for_approval(&checks::Reach {
            kind: &record.kind,
            text,
            stated: origin.stated,
        }));
    }

    /// Applies proposed Memory `record` once the user states it in Main. A proposal this batch
    /// made or settled is gated in place.
    pub(super) async fn regate_memory(
        &self,
        record: &mut DerivedRecord,
        plan: &mut Plan,
    ) -> Checked<()> {
        let evidence = self.observations(&record.evidence).await?;
        let origin = Origin::of(&evidence.iter().collect::<Vec<_>>());
        if !origin.stated {
            return Ok(());
        }
        let is_add = |change: &DreamChange| {
            change.operation == "add" && change.record_id.as_deref() == Some(&record.id)
        };
        let planned = plan
            .settled
            .iter_mut()
            .map(|(change, _)| change)
            .find(|change| is_add(change))
            .or_else(|| {
                plan.changes
                    .iter_mut()
                    .find(|change| is_add(change) && change.status == "proposed")
            });
        if let Some(planned) = planned {
            Self::gate_memory(planned, record, &record.text, &origin);
            if planned.gate.as_deref() == Some("auto") {
                record.status = "active".to_owned();
            }
            return Ok(());
        }
        let Some(mut proposed) = records::pending_add(self.pool, &record.id, "proposed").await?
        else {
            return Ok(());
        };
        Self::gate_memory(&mut proposed, record, &record.text, &origin);
        if proposed.gate.as_deref() == Some("auto") {
            record.status = "active".to_owned();
            plan.regated.push(proposed);
        }
        Ok(())
    }
}
