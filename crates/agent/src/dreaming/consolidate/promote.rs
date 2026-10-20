//! Promotion (ADR 0035): the global dream writes Memory directly only when the user stated the
//! claim in Main. A claim raised from one Project's dream stays in that Project's Memory, and
//! its global record waits; seen under two Project scopes it is proposed for approval, labeled
//! with its Projects, and applies once the user states it in Main. Raised Observations never support global Guidance.
//! What a Project raised counts for nothing once that Project is Isolated.
use serde_json::json;
use sqlx::Row;

use super::{Checked, Consolidator, Plan};
use crate::{
    dreaming::{
        checks,
        records::{self, DerivedRecord, DreamChange},
    },
    observations::{Observation, Provenance},
};
use rushdino_common::Result;

/// Where the user evidence of a global claim comes from.
#[derive(Default)]
pub(super) struct Origin {
    /// The user said it in Main.
    pub stated: bool,
    /// The Projects whose dreams raised it, as (id, name), in order of first citation.
    pub projects: Vec<(String, String)>,
    /// Some of it was raised by a Project that is now Isolated, and counts for nothing.
    pub isolated: bool,
}

impl Origin {
    /// Whether the claim waits in its one Project's Memory rather than reaching the global
    /// scope.
    pub fn waits(&self) -> bool {
        !self.stated && (self.projects.len() == 1 || self.only_isolated())
    }

    /// Whether the only user evidence was raised by Projects that are now Isolated.
    pub fn only_isolated(&self) -> bool {
        self.isolated && !self.stated && self.projects.is_empty()
    }
}

impl Consolidator<'_> {
    /// The origin of `evidence` for the global dream; a Project dream's claims have none.
    pub(super) async fn origin(&self, evidence: &[&Observation]) -> Result<Origin> {
        if self.scope.project().is_some() {
            return Ok(Origin::default());
        }
        let mut origin = Origin::default();
        for observation in evidence {
            if observation.provenance != Provenance::User {
                continue;
            }
            let Some(project) = &observation.evidence.raised_from else {
                origin.stated = true;
                continue;
            };
            if origin.projects.iter().any(|(id, _)| id == project) {
                continue;
            }
            let row = sqlx::query("SELECT name, isolated FROM projects WHERE id=?1")
                .bind(project)
                .fetch_optional(&**self.pool)
                .await?;
            let (name, isolated) = match row {
                Some(row) => (row.try_get("name")?, row.try_get("isolated")?),
                None => (project.clone(), false),
            };
            if isolated {
                origin.isolated = true;
                continue;
            }
            origin.projects.push((project.clone(), name));
        }
        Ok(origin)
    }

    /// Gates Memory `change` of `record` by its `origin`: applied when stated in Main,
    /// otherwise proposed for approval, labeled with the Projects that raised it.
    pub(super) fn gate_memory(
        change: &mut DreamChange,
        record: &DerivedRecord,
        text: &str,
        origin: &Origin,
    ) {
        let waits = checks::waits_for_approval(&checks::Reach {
            kind: &record.kind,
            target: record.target.as_deref(),
            claim_scope: &record.claim_scope,
            text,
            stated: origin.stated,
        });
        let waits = match waits {
            Some(_) if origin.projects.len() >= 2 => Some(format!(
                "seen under the Projects {}; Memory the user did not state in Main waits for \
                 approval",
                origin
                    .projects
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(" and ")
            )),
            other => other,
        };
        change.gated(waits);
        if !origin.projects.is_empty() {
            change.detail["projects"] = json!(origin
                .projects
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name}))
                .collect::<Vec<_>>());
        }
    }

    /// Reconsiders waiting global Memory `record` now that it has more evidence: it is proposed
    /// once the user states it in Main or a second Project raises it.
    pub(super) async fn settle_memory(
        &self,
        record: &mut DerivedRecord,
        plan: &mut Plan,
    ) -> Checked<()> {
        let evidence = self.observations(&record.evidence).await?;
        let origin = self.origin(&evidence.iter().collect::<Vec<_>>()).await?;
        if origin.waits() {
            return Ok(());
        }
        let planned = plan
            .changes
            .iter()
            .find(|change| {
                change.operation == "add" && change.record_id.as_deref() == Some(&record.id)
            })
            .cloned();
        let mut waiting = match planned {
            Some(change) => change,
            None => match records::pending_add(self.pool, &record.id, "waiting").await? {
                Some(change) => change,
                None => return Ok(()),
            },
        };
        waiting.status = "proposed".to_owned();
        Self::gate_memory(&mut waiting, record, &record.text, &origin);
        record.status = "proposed".to_owned();
        plan.settled.push((waiting, record.text.clone()));
        Ok(())
    }

    /// Applies proposed global Memory `record` once the user states it in Main; a claim two
    /// Projects raised then needs no approval. A proposal this batch made or settled is gated in
    /// place.
    pub(super) async fn regate_memory(
        &self,
        record: &mut DerivedRecord,
        plan: &mut Plan,
    ) -> Checked<()> {
        let evidence = self.observations(&record.evidence).await?;
        let origin = self.origin(&evidence.iter().collect::<Vec<_>>()).await?;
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
