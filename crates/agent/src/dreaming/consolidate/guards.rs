use chrono::Utc;
use rushdino_common::Result;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::{
    dreaming::{
        checks::{self, Claim},
        records::{self, DerivedRecord},
    },
    observations::{Observation, ObservationStore, Provenance},
};

use super::{Checked, Consolidator, Labels, Proposed, Stop};

const MEMORY_CHARS: usize = 500;
const FAITHFUL_THRESHOLD: f64 = 0.5;

impl Consolidator<'_> {
    /// Refuses a claim whose key was undone, rejected or expired, until Observations from two
    /// distinct root runs after that support it (counting those of operations it blocked
    /// since), or the user pinned an instruction on its attribute.
    pub(super) async fn unblocked(&self, claim: &Claim, evidence: &[String]) -> Checked<()> {
        let attribute = records::canonical_attribute(self.pool, &claim.attribute).await?;
        let Some((rejection, at)) =
            records::rejection_of(self.pool, &claim.subject, &attribute, &claim.scope).await?
        else {
            return Ok(());
        };
        if self.pinned_since(&attribute, at).await? {
            return Ok(());
        }
        let mut ids = evidence.to_vec();
        ids.extend(records::blocked_evidence(self.pool, &rejection).await?);
        let roots = roots_after(self.pool, &self.observations(&ids).await?, at).await?;
        if roots >= 2 {
            return Ok(());
        }
        Err(Stop::Block(
            format!(
                "this claim was turned down; it waits for support from two distinct runs since \
                 (now {roots}) or the user stating it"
            ),
            rejection,
        ))
    }

    /// Refuses a retire, merge or split of `records` that was undone, rejected or expired,
    /// until cited Observations from two distinct root runs after it support it (counting
    /// those of the edits it blocked since).
    pub(super) async fn edit_unblocked(
        &self,
        operation: &str,
        records: &[String],
        evidence: &[String],
    ) -> Checked<()> {
        let Some((rejection, at)) =
            records::turned_down_edit(self.pool, operation, records).await?
        else {
            return Ok(());
        };
        let mut ids = evidence.to_vec();
        ids.extend(records::blocked_evidence(self.pool, &rejection).await?);
        let roots = roots_after(self.pool, &self.observations(&ids).await?, at).await?;
        if roots >= 2 {
            return Ok(());
        }
        Err(Stop::Block(
            format!(
                "this {operation} was turned down; it waits for two distinct runs since (now \
                 {roots})"
            ),
            rejection,
        ))
    }

    /// Whether the user pinned an instruction on `attribute` after `at`.
    async fn pinned_since(&self, attribute: &str, at: chrono::DateTime<Utc>) -> Result<bool> {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT attribute, instructed_at FROM pinned_instructions WHERE removed_at IS NULL AND scope_owner=''",
        )
        .fetch_all(&**self.pool)
        .await?;
        let attribute = checks::normalize(attribute);
        Ok(rows.into_iter().any(|(pinned, instructed)| {
            checks::normalize(&pinned) == attribute
                && instructed
                    .as_deref()
                    .and_then(parse_time)
                    .is_some_and(|instructed| instructed > at)
        }))
    }

    /// `claim` with its attribute named as the claim attribute registry names it, when the
    /// registry knows it or an alias of it; an unknown attribute stays as proposed.
    pub(super) async fn registered(&self, mut claim: Claim) -> Result<Claim> {
        claim.attribute = records::canonical_attribute(self.pool, &claim.attribute).await?;
        Ok(claim)
    }

    /// Check that `text` says only what `sources` say.
    pub(in crate::dreaming) async fn faithful(
        &self,
        text: &str,
        sources: &[String],
    ) -> Checked<()> {
        let route = self
            .routes
            .get(self.scope_bot)
            .map_err(|e| Stop::Defer(e.to_string()))?;
        match route.judge.faithful_chance(text, sources).await {
            Ok(chance) if chance >= FAITHFUL_THRESHOLD => Ok(()),
            Ok(_) => Err(Stop::Drop(
                "the meaning check found the text unfaithful to its sources".to_owned(),
            )),
            Err(error) => Err(Stop::Defer(format!("evaluation is unavailable: {error}"))),
        }
    }

    pub(super) async fn team_sources(&self, ids: &[String]) -> Checked<Vec<String>> {
        super::super::team_nominations::sources(self.pool, ids)
            .await?
            .ok_or_else(|| Stop::Defer("team evidence awaits approved nominations".into()))
    }

    pub(super) async fn observations(&self, ids: &[String]) -> Result<Vec<Observation>> {
        let store = ObservationStore::new(self.pool.clone());
        store.by_ids(ids).await
    }

    pub(in crate::dreaming) async fn sources(&self, ids: &[String]) -> Result<Vec<String>> {
        Ok(contents(
            &self.observations(ids).await?.iter().collect::<Vec<_>>(),
        ))
    }
}

fn parse_time(value: &str) -> Option<chrono::DateTime<Utc>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

/// When the turn behind `observation` happened: its user message, else its extraction.
async fn happened_at(
    pool: &SqlitePool,
    observation: &Observation,
) -> Result<chrono::DateTime<Utc>> {
    if let Some(message) = &observation.evidence.user_message_id {
        let sent: Option<String> =
            sqlx::query_scalar("SELECT created_at FROM messages WHERE id=?1")
                .bind(message)
                .fetch_optional(pool)
                .await?;
        if let Some(sent) = sent.as_deref().and_then(parse_time) {
            return Ok(sent);
        }
    }
    Ok(parse_time(&observation.created_at).unwrap_or_else(Utc::now))
}

/// The distinct root runs among `observations` whose turn happened after `at`.
pub(in crate::dreaming) async fn roots_after(
    pool: &SqlitePool,
    observations: &[Observation],
    at: chrono::DateTime<Utc>,
) -> Result<usize> {
    let mut roots = std::collections::HashSet::new();
    for observation in observations {
        if happened_at(pool, observation).await? > at {
            roots.insert(root_run(observation));
        }
    }
    Ok(roots.len())
}

/// The root run an Observation came from: each user turn in Main starts one.
fn root_run(observation: &Observation) -> String {
    let evidence = &observation.evidence;
    evidence
        .run_id
        .clone()
        .or_else(|| evidence.user_message_id.clone())
        .or_else(|| evidence.message_id.clone())
        .or_else(|| evidence.tool_call_id.clone())
        .unwrap_or_else(|| observation.id.clone())
}

pub(super) fn cited<'a>(
    labels_cited: &[String],
    labels: &Labels<'a>,
) -> Checked<Vec<&'a Observation>> {
    let evidence = cited_optional(labels_cited, labels)?;
    if evidence.is_empty() {
        return Err(Stop::Drop("the operation cites no Observation".to_owned()));
    }
    Ok(evidence)
}

pub(super) fn cited_ids(proposed: &Proposed, labels: &Labels<'_>) -> Checked<Vec<String>> {
    Ok(cited_optional(&proposed.evidence, labels)?
        .iter()
        .map(|observation| observation.id.clone())
        .collect())
}

pub(super) fn cited_optional<'a>(
    labels_cited: &[String],
    labels: &Labels<'a>,
) -> Checked<Vec<&'a Observation>> {
    labels_cited
        .iter()
        .map(|label| {
            labels
                .observations
                .get(label)
                .copied()
                .ok_or_else(|| Stop::Drop(format!("evidence {label} is not an Observation")))
        })
        .collect()
}

pub(super) fn supported_record(record: &DerivedRecord) -> Checked<()> {
    if record.kind == "guidance" && !checks::guidance_target_supported(record.target.as_deref()) {
        return Err(Stop::Drop(format!(
            "Guidance target {} is not supported for delivery in this scope",
            record.target.as_deref().unwrap_or("<missing>")
        )));
    }
    if record.kind == "guidance"
        && record.target.as_deref() == Some("team")
        && (record.claim_scope != "global" || record.memory_scope != crate::memory_scope::GENERAL)
    {
        return Err(Stop::Drop(
            "team Guidance requires global, general scope".to_owned(),
        ));
    }
    Ok(())
}

/// Only user and system Observations may support Guidance (ADR 0035).
pub(super) fn supports_guidance(evidence: &[&Observation]) -> Checked<()> {
    let unsupported: Vec<&str> = evidence
        .iter()
        .map(|observation| observation.provenance)
        .filter(|provenance| !matches!(provenance, Provenance::User | Provenance::System))
        .map(Provenance::as_str)
        .collect();
    if unsupported.is_empty() {
        Ok(())
    } else {
        Err(Stop::Drop(format!(
            "Guidance rests only on user or system Observations; this cites {}",
            unsupported.join(", ")
        )))
    }
}

/// Guidance `evidence` without its newest item, which the comprehension test holds out; all
/// of it when there is only one.
pub(super) fn held_in<T>(evidence: &[T]) -> &[T] {
    match evidence.len() {
        0 | 1 => evidence,
        len => &evidence[..len - 1],
    }
}

pub(super) fn contents(evidence: &[&Observation]) -> Vec<String> {
    evidence
        .iter()
        .map(|observation| observation.content.clone())
        .collect()
}

pub(super) fn kind_of(proposed: &Proposed) -> Checked<String> {
    match proposed.kind.as_deref() {
        Some(kind @ ("memory" | "guidance")) => Ok(kind.to_owned()),
        _ => Err(Stop::Drop("an add is memory or guidance".to_owned())),
    }
}

/// The claim `proposed` states, inheriting what it leaves out from `parent`.
pub(super) fn claim_of(proposed: &Proposed, parent: Option<&DerivedRecord>) -> Checked<Claim> {
    let pick = |value: &Option<String>, inherited: Option<&String>| {
        value
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| inherited.cloned())
    };
    let subject = pick(&proposed.subject, parent.map(|parent| &parent.subject));
    let attribute = pick(&proposed.attribute, parent.map(|parent| &parent.attribute));
    let (Some(subject), Some(attribute)) = (subject, attribute) else {
        return Err(Stop::Drop(
            "a claim names its subject and attribute".to_owned(),
        ));
    };
    let scope = pick(&proposed.scope, parent.map(|parent| &parent.claim_scope))
        .unwrap_or_else(|| "global".to_owned());
    if !checks::valid_claim_scope(&scope) {
        return Err(Stop::Drop(format!("{scope} is not a claim scope")));
    }
    let polarity = pick(&proposed.polarity, parent.map(|parent| &parent.polarity))
        .unwrap_or_else(|| "positive".to_owned());
    if !matches!(polarity.as_str(), "positive" | "negative") {
        return Err(Stop::Drop(format!("{polarity} is not a polarity")));
    }
    Ok(Claim {
        subject,
        attribute,
        scope,
        polarity,
        conditions: pick(
            &proposed.conditions,
            parent.map(|parent| &parent.conditions),
        )
        .unwrap_or_default(),
    })
}

/// The Issue a Guidance `add` names, else its whole claim, so items that name none share an
/// Issue only with the same claim.
pub(super) fn issue_of(proposed: &Proposed, claim: &Claim) -> String {
    match proposed.issue.as_deref().map(str::trim) {
        Some(issue) if !issue.is_empty() => issue.to_owned(),
        _ => format!(
            "{} {} ({}, {}, {})",
            claim.subject.trim(),
            claim.attribute.trim(),
            claim.polarity,
            claim.scope,
            claim.conditions.trim()
        ),
    }
}

pub(super) fn claim_of_record(record: &DerivedRecord) -> Claim {
    Claim {
        subject: record.subject.clone(),
        attribute: record.attribute.clone(),
        scope: record.claim_scope.clone(),
        polarity: record.polarity.clone(),
        conditions: record.conditions.clone(),
    }
}

pub(super) fn text_of(proposed: &Proposed, kind: &str) -> Checked<String> {
    let text = proposed
        .text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| Stop::Drop("the operation has no text".to_owned()))?
        .to_owned();
    if kind == "guidance" {
        if let Some(reason) = checks::guidance_form(&text) {
            return Err(Stop::Drop(reason));
        }
    } else if text.chars().count() > MEMORY_CHARS {
        return Err(Stop::Drop(format!(
            "a Memory record is at most {MEMORY_CHARS} characters"
        )));
    }
    Ok(text)
}

/// The near-miss request `proposed` names, if any.
pub(super) fn near_miss_of(proposed: &Proposed, labels: &Labels<'_>) -> Checked<Option<String>> {
    proposed
        .near_miss
        .as_deref()
        .map(|label| {
            labels
                .requests
                .get(label)
                .cloned()
                .ok_or_else(|| Stop::Drop(format!("near-miss {label} is not a request")))
        })
        .transpose()
}

pub(super) fn with_near_miss(mut detail: Value, near_miss: Option<&str>) -> Value {
    if let (Some(object), Some(near_miss)) = (detail.as_object_mut(), near_miss) {
        object.insert("nearMiss".to_owned(), Value::from(near_miss));
    }
    detail
}

pub(in crate::dreaming) fn kept_qualifiers(qualifiers: &[String], text: &str) -> Checked<()> {
    match checks::lost_qualifier(qualifiers, text) {
        Some(lost) => Err(Stop::Drop(format!(
            "the new text drops the qualifier \"{lost}\""
        ))),
        None => Ok(()),
    }
}

pub(super) fn record_of(
    label: Option<&str>,
    labels: &Labels<'_>,
    known: &[DerivedRecord],
) -> Checked<DerivedRecord> {
    let id = label
        .and_then(|label| labels.records.get(label))
        .ok_or_else(|| Stop::Drop(format!("{} is not a record", label.unwrap_or("nothing"))))?;
    known
        .iter()
        .find(|record| &record.id == id)
        .cloned()
        .ok_or_else(|| Stop::Drop(format!("record {id} is no longer current")))
}

/// The record `label` names, when it is active: a record still waiting for its comprehension
/// test cannot be edited.
pub(super) fn active_record_of(
    label: Option<&str>,
    labels: &Labels<'_>,
    known: &[DerivedRecord],
) -> Checked<DerivedRecord> {
    let record = record_of(label, labels, known)?;
    if record.status != "active" {
        return Err(Stop::Drop(format!(
            "record {} is not yet active",
            record.id
        )));
    }
    Ok(record)
}

/// The key of the edit `proposed` names, at the records' current versions, matching
/// `records::pending_edits`.
pub(super) fn edit_key(
    proposed: &Proposed,
    labels: &Labels<'_>,
    known: &[DerivedRecord],
) -> Option<records::EditKey> {
    let named: Vec<&String> = match proposed.op.as_str() {
        "rephrase" | "retire" | "delete" | "reclassify" | "split" => {
            proposed.record.iter().collect()
        }
        "merge" | "flag_conflict" => proposed.records.iter().collect(),
        _ => return None,
    };
    let records = named
        .into_iter()
        .map(|label| {
            let id = labels.records.get(label)?;
            let version = known.iter().find(|record| &record.id == id)?.version;
            Some((
                id.clone(),
                (proposed.op != "flag_conflict").then_some(version),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    records::edit_key(&proposed.op, records)
}
