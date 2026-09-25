use super::*;
use chrono::{SecondsFormat, Utc};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize)]
struct DigestContent<'a> {
    schema_version: u32,
    archive_id: &'a str,
    kind: ArchiveKind,
    invocation_id: &'a str,
    owner_id: &'a str,
    work_id: &'a str,
    archived_at: &'a str,
    process_identity: &'a Option<ProcessIdentity>,
    result: &'a Value,
    payload: &'a ArchivePayload,
}

impl ResultArchive {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::orchestration) fn probe(
        invocation_id: String,
        owner_id: String,
        work_id: String,
        identity: Option<ProcessIdentity>,
        result: Value,
        settlement: ReservationSettlement,
        known: bool,
        no_launch: bool,
    ) -> Result<Self, StoreError> {
        Self::new(
            ArchiveKind::Probe,
            invocation_id,
            owner_id,
            work_id,
            identity,
            result,
            ArchivePayload::Probe {
                settlement,
                known,
                no_launch,
            },
        )
    }

    pub(in crate::orchestration) fn planning(
        invocation_id: String,
        owner_id: String,
        work_id: String,
        identity: Option<ProcessIdentity>,
        result: Value,
        verdict: &PlanningVerdict,
        timeout_ms: u64,
    ) -> Result<Self, StoreError> {
        Self::new(
            ArchiveKind::Planning,
            invocation_id,
            owner_id,
            work_id,
            identity,
            result,
            ArchivePayload::Planning {
                verdict: ArchivedPlanningVerdict::from_verdict(verdict),
                timeout_ms,
            },
        )
    }

    pub(in crate::orchestration) fn new(
        kind: ArchiveKind,
        invocation_id: String,
        owner_id: String,
        work_id: String,
        process_identity: Option<ProcessIdentity>,
        result: Value,
        payload: ArchivePayload,
    ) -> Result<Self, StoreError> {
        let mut archive = Self {
            schema_version: ARCHIVE_SCHEMA_VERSION,
            archive_id: uuid::Uuid::new_v4().to_string(),
            kind,
            invocation_id,
            owner_id,
            work_id,
            archived_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            process_identity,
            result,
            payload,
            payload_digest: String::new(),
        };
        archive.payload_digest = archive.calculate_digest()?;
        archive.validate(None)?;
        Ok(archive)
    }

    fn content(&self) -> DigestContent<'_> {
        DigestContent {
            schema_version: self.schema_version,
            archive_id: &self.archive_id,
            kind: self.kind,
            invocation_id: &self.invocation_id,
            owner_id: &self.owner_id,
            work_id: &self.work_id,
            archived_at: &self.archived_at,
            process_identity: &self.process_identity,
            result: &self.result,
            payload: &self.payload,
        }
    }

    fn calculate_digest(&self) -> Result<String, StoreError> {
        let bytes = serde_json::to_vec(&self.content())
            .map_err(|_| StoreError::Invalid("invalid_result_archive"))?;
        Ok(hex_digest(&bytes))
    }

    pub(in crate::orchestration) fn validate(
        &self,
        expected_path: Option<&Path>,
    ) -> Result<(), StoreError> {
        if self.schema_version != ARCHIVE_SCHEMA_VERSION
            || uuid::Uuid::parse_str(&self.archive_id).is_err()
            || self.invocation_id.is_empty()
            || self.owner_id.is_empty()
            || self.work_id.is_empty()
            || self.invocation_id.len() > 128
            || self.owner_id.len() > 256
            || self.work_id.len() > 256
            || self.calculate_digest()? != self.payload_digest
        {
            return Err(StoreError::Corrupt("result archive"));
        }
        let expected_name = format!("{}.json", archive_path_key(&self.invocation_id));
        if expected_path.is_some_and(|path| {
            path.file_name().and_then(|name| name.to_str()) != Some(expected_name.as_str())
        }) {
            return Err(StoreError::Corrupt("result archive identity"));
        }
        if let Some(identity) = &self.process_identity {
            if identity.pid == 0
                || identity.invocation_token.is_empty()
                || identity.invocation_token.len() > 256
                || identity
                    .start_marker
                    .as_ref()
                    .is_some_and(|marker| marker.len() > 256)
            {
                return Err(StoreError::Corrupt("result archive process identity"));
            }
        }
        if serde_json::to_vec(self)
            .map_err(|_| StoreError::Invalid("invalid_result_archive"))?
            .len()
            > MAX_ARCHIVE_BYTES
        {
            return Err(StoreError::Corrupt("oversized result archive"));
        }
        self.validate_payload()
    }

    fn validate_payload(&self) -> Result<(), StoreError> {
        match (&self.kind, &self.payload) {
            (
                ArchiveKind::Coding,
                ArchivePayload::Coding {
                    settlement,
                    known,
                    no_launch,
                    candidate_id,
                    candidate_digest,
                },
            ) => {
                if *known
                    != (self.result["processStopped"] == true
                        && (self.result["effectsKnown"] == true
                            || self.result["code"] == "stop_requested"))
                    || (*no_launch && (self.process_identity.is_some() || !*known))
                    || (!*no_launch && *known && self.process_identity.is_none())
                    || (!*known && !matches!(settlement, ReservationSettlement::Unknown))
                    || (*no_launch && !matches!(settlement, ReservationSettlement::NoLaunch { .. }))
                    || (*known
                        && !*no_launch
                        && !matches!(settlement, ReservationSettlement::Finished { .. }))
                    || candidate_id.is_some() != candidate_digest.is_some()
                    || candidate_id.is_some()
                        && (!*known || *no_launch || self.result["code"] != "candidate_recorded")
                    || candidate_id
                        .as_ref()
                        .is_some_and(|id| uuid::Uuid::parse_str(id).is_err())
                    || candidate_digest
                        .as_ref()
                        .is_some_and(|d| d.len() != 64 || !d.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(StoreError::Corrupt("coding result archive"));
                }
            }
            (
                ArchiveKind::Probe,
                ArchivePayload::Probe {
                    settlement,
                    known,
                    no_launch,
                },
            ) => {
                let stopped = self.result["processStopped"] == true;
                let effects_known = self.result["effectsKnown"] == true;
                let stop_was_requested = self.result["code"] == "stop_requested";
                if *known != (stopped && (effects_known || stop_was_requested))
                    || *no_launch && (!known || self.process_identity.is_some())
                    || !*no_launch
                        && *known
                        && !matches!(settlement, ReservationSettlement::Finished { .. })
                    || !*known && !matches!(settlement, ReservationSettlement::Unknown)
                    || *no_launch && !matches!(settlement, ReservationSettlement::NoLaunch { .. })
                    || self.process_identity.is_none() && !*no_launch && *known
                {
                    return Err(StoreError::Corrupt("probe result archive outcome"));
                }
            }
            (ArchiveKind::Planning, ArchivePayload::Planning { verdict, .. }) => {
                let (code, known, no_launch) = match verdict {
                    ArchivedPlanningVerdict::NoLaunch { code, .. } => (code.as_str(), true, true),
                    ArchivedPlanningVerdict::Unknown { code } => (code.as_str(), false, false),
                    ArchivedPlanningVerdict::Stopped { code } => (code.as_str(), true, false),
                    ArchivedPlanningVerdict::Rejected { code, usage, .. } => {
                        validate_usage(*usage)?;
                        (code.as_str(), true, false)
                    }
                    ArchivedPlanningVerdict::Valid { .. } => ("plan_valid", true, false),
                };
                let result_code = code;
                if self.result["code"].as_str() != Some(result_code)
                    || self.result["processStopped"].as_bool().is_none()
                    || self.result["effectsKnown"].as_bool().is_none()
                    || known
                        != (self.result["processStopped"] == true
                            && (self.result["effectsKnown"] == true
                                || self.result["code"] == "stop_requested"))
                    || no_launch && self.process_identity.is_some()
                    || known && !no_launch && self.process_identity.is_none()
                {
                    return Err(StoreError::Corrupt("planning archive result"));
                }
                if let ArchivedPlanningVerdict::Valid {
                    plan,
                    digest,
                    usage,
                    effective_model,
                    ..
                } = verdict
                {
                    validate_usage(*usage)?;
                    if self.process_identity.is_none()
                        || effective_model
                            .as_deref()
                            .is_some_and(|m| m != "fixture-model")
                        || self.result["actualTokens"] != serde_json::json!(usage.tokens)
                        || self.result["actualCostUsd"] != serde_json::json!(usage.cost_usd)
                        || self.result["effectiveModel"] != serde_json::json!(effective_model)
                        || rushdino_common::orchestration::plan_digest(plan)
                            .ok()
                            .as_deref()
                            != Some(digest)
                    {
                        return Err(StoreError::Corrupt("planning archive plan"));
                    }
                }
            }
            _ => return Err(StoreError::Corrupt("result archive kind")),
        }
        Ok(())
    }

    pub(in crate::orchestration) fn process_identity_json(&self) -> Result<String, StoreError> {
        serde_json::to_string(&self.process_identity)
            .map_err(|_| StoreError::Invalid("invalid_result_archive"))
    }

    pub(in crate::orchestration) fn kind_str(&self) -> &'static str {
        match self.kind {
            ArchiveKind::Probe => "probe",
            ArchiveKind::Planning => "planning",
            ArchiveKind::Coding => "coding",
        }
    }

    pub(in crate::orchestration) fn key_path(&self, root: &Path) -> PathBuf {
        Self::path_for(root, &self.invocation_id)
    }

    pub(in crate::orchestration) fn path_for(root: &Path, invocation_id: &str) -> PathBuf {
        root.join(format!("{}.json", archive_path_key(invocation_id)))
    }

    pub(in crate::orchestration) async fn read(path: &Path) -> Result<Self, StoreError> {
        let metadata = tokio::fs::symlink_metadata(path)
            .await
            .map_err(|_| StoreError::Corrupt("result archive file"))?;
        if !metadata.file_type().is_file() || metadata.len() > MAX_ARCHIVE_BYTES as u64 {
            return Err(StoreError::Corrupt("result archive file"));
        }
        let bytes = tokio::fs::read(path)
            .await
            .map_err(|_| StoreError::Corrupt("result archive file"))?;
        if bytes.len() > MAX_ARCHIVE_BYTES {
            return Err(StoreError::Corrupt("oversized result archive"));
        }
        let archive: Self = serde_json::from_slice(&bytes)
            .map_err(|_| StoreError::Corrupt("result archive encoding"))?;
        archive.validate(Some(path))?;
        Ok(archive)
    }
}

fn validate_usage(usage: ArchivedUsage) -> Result<(), StoreError> {
    if usage.tokens.is_some_and(|tokens| tokens > i64::MAX as u64)
        || usage
            .cost_usd
            .is_some_and(|cost| !cost.is_finite() || cost < 0.0)
    {
        return Err(StoreError::Corrupt("result archive usage"));
    }
    Ok(())
}

fn archive_path_key(invocation_id: &str) -> String {
    hex_digest(invocation_id.as_bytes())
}

fn hex_digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}
